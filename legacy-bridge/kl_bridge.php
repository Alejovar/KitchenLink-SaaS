<?php
/**
 * KitchenLink — puente de sesión JWT → PHP (solo durante el strangler).
 *
 * Se carga con `auto_prepend_file` en el despliegue del PHP legado. No modifica el código PHP.
 * Si la petición trae un ID token válido (cabecera `Authorization: Bearer …` o cookie
 * `kl_id_token`), llena `$_SESSION` igual que `login_handler.php`, de modo que
 * `security/check_session.php` acepta la sesión.
 *
 * Reglas:
 * - Solo el tenant piloto (`KL_PILOT_TENANT_ID`): el PHP es mono-tenant.
 * - Sesión única: `users.session_token` guarda `kl:{kl_sv}:{hash}`. Un token con `kl_sv` menor
 *   que el guardado se ignora (sesión reemplazada por un login más reciente).
 * - Sin token, o con token inválido, no hace nada: el PHP sigue con su propio login.
 *
 * Configuración (variables de entorno del contenedor PHP; nunca en el código):
 *   KL_BRIDGE_MODE      cognito | local      (local solo con KL_ENV=local)
 *   KL_PILOT_TENANT_ID  UUID del tenant piloto
 *   KL_COGNITO_ISSUER   https://cognito-idp.{region}.amazonaws.com/{pool}   (modo cognito)
 *   KL_COGNITO_CLIENT_ID                                                     (modo cognito)
 *   KL_LOCAL_JWT_SECRET secreto HS256                                        (modo local)
 */

declare(strict_types=1);

$kl_bridge_ctx = kl_bridge_prepare();
if ($kl_bridge_ctx !== null) {
    // En alcance global, como lo hace el PHP: así `$conn` queda disponible para
    // check_session.php (que usa require_once del mismo archivo).
    // Ruta fija del PHP legado (KL_PHP_ROOT, por defecto el DOCUMENT_ROOT del servidor) y
    // verificada con realpath: nunca se incluye un archivo fuera de esa raíz.
    $kl_root = realpath(getenv('KL_PHP_ROOT') ?: ($_SERVER['DOCUMENT_ROOT'] ?? ''));
    $kl_db = $kl_root ? realpath($kl_root . '/src/php/db_connection.php') : false;
    if ($kl_db !== false && strpos($kl_db, $kl_root . DIRECTORY_SEPARATOR) === 0) {
        require_once $kl_db;
    }
    if (isset($conn) && !$conn->connect_error) {
        kl_bridge_apply($kl_bridge_ctx, $conn);
    }
}
unset($kl_bridge_ctx);

/** Valida el token y devuelve el contexto de sesión, o null si no aplica. */
function kl_bridge_prepare(): ?array
{
    $token = kl_bridge_token();
    if ($token === null) {
        return null;
    }
    $claims = kl_bridge_verify($token);
    if ($claims === null) {
        return null;
    }
    $pilot = getenv('KL_PILOT_TENANT_ID') ?: '';
    if ($pilot === '' || ($claims['custom:tenant_id'] ?? '') !== $pilot) {
        return null;
    }
    $roleId = kl_bridge_role_id((string)($claims['custom:role'] ?? ''));
    $userId = (int)($claims['custom:legacy_user_id'] ?? 0);
    $sv = (int)($claims['kl_sv'] ?? -1);
    if ($roleId === null || $userId <= 0 || $sv < 0) {
        return null;
    }
    return [
        'user_id' => $userId,
        'rol_id' => $roleId,
        'name' => (string)($claims['name'] ?? ''),
        'sv' => $sv,
        'token' => 'kl:' . $sv . ':' . hash('sha256', ($claims['sub'] ?? '') . '#' . $sv),
    ];
}

function kl_bridge_apply(array $ctx, mysqli $conn): void
{
    if (!kl_bridge_sync_token($conn, $ctx['user_id'], $ctx['sv'], $ctx['token'])) {
        return; // sesión reemplazada o usuario inexistente
    }
    if (session_status() === PHP_SESSION_NONE) {
        session_start();
    }
    $_SESSION['loggedin'] = true;
    $_SESSION['user_id'] = $ctx['user_id'];
    $_SESSION['user_name'] = $ctx['name'];
    $_SESSION['rol_id'] = $ctx['rol_id'];
    $_SESSION['session_token'] = $ctx['token'];
    $_SESSION['kl_bridge'] = true;
}

function kl_bridge_token(): ?string
{
    $h = $_SERVER['HTTP_AUTHORIZATION'] ?? $_SERVER['REDIRECT_HTTP_AUTHORIZATION'] ?? '';
    if (stripos($h, 'Bearer ') === 0) {
        return trim(substr($h, 7));
    }
    $c = $_COOKIE['kl_id_token'] ?? '';
    return $c !== '' ? $c : null;
}

function kl_bridge_b64(string $s): string|false
{
    return base64_decode(strtr($s, '-_', '+/') . str_repeat('=', (4 - strlen($s) % 4) % 4), true);
}

/** Verifica firma, emisor, audiencia, token_use y expiración. Devuelve los claims o null. */
function kl_bridge_verify(string $jwt): ?array
{
    $parts = explode('.', $jwt);
    if (count($parts) !== 3) {
        return null;
    }
    [$h64, $p64, $s64] = $parts;
    $header = json_decode((string)kl_bridge_b64($h64), true);
    $claims = json_decode((string)kl_bridge_b64($p64), true);
    $sig = kl_bridge_b64($s64);
    if (!is_array($header) || !is_array($claims) || $sig === false) {
        return null;
    }
    $signed = $h64 . '.' . $p64;
    $mode = getenv('KL_BRIDGE_MODE') ?: 'cognito';

    if ($mode === 'local') {
        $secret = getenv('KL_LOCAL_JWT_SECRET') ?: '';
        if (getenv('KL_ENV') !== 'local' || $secret === '' || ($header['alg'] ?? '') !== 'HS256') {
            return null;
        }
        if (!hash_equals(hash_hmac('sha256', $signed, $secret, true), $sig)) {
            return null;
        }
        if (($claims['iss'] ?? '') !== 'kitchenlink-local') {
            return null;
        }
    } else {
        $issuer = rtrim(getenv('KL_COGNITO_ISSUER') ?: '', '/');
        $client = getenv('KL_COGNITO_CLIENT_ID') ?: '';
        if ($issuer === '' || $client === '' || ($header['alg'] ?? '') !== 'RS256') {
            return null;
        }
        $pem = kl_bridge_jwk_pem($issuer, (string)($header['kid'] ?? ''));
        if ($pem === null || openssl_verify($signed, $sig, $pem, OPENSSL_ALGO_SHA256) !== 1) {
            return null;
        }
        if (($claims['iss'] ?? '') !== $issuer || ($claims['aud'] ?? '') !== $client) {
            return null;
        }
    }
    if (($claims['token_use'] ?? '') !== 'id') {
        return null;
    }
    if ((int)($claims['exp'] ?? 0) <= time()) {
        return null;
    }
    return $claims;
}

/** JWKS de Cognito con caché de 1 h en disco; se recarga ante un `kid` desconocido. */
function kl_bridge_jwk_pem(string $issuer, string $kid): ?string
{
    $cache = sys_get_temp_dir() . '/kl_jwks_' . hash('sha256', $issuer) . '.json';
    for ($attempt = 0; $attempt < 2; $attempt++) {
        $fresh = is_file($cache) && filemtime($cache) > time() - 3600 && $attempt === 0;
        $raw = $fresh ? @file_get_contents($cache) : @file_get_contents(
            $issuer . '/.well-known/jwks.json',
            false,
            stream_context_create(['http' => ['timeout' => 3]])
        );
        if ($raw === false) {
            return null;
        }
        $jwks = json_decode($raw, true);
        if (!$fresh && is_array($jwks)) {
            @file_put_contents($cache, $raw, LOCK_EX);
        }
        foreach (($jwks['keys'] ?? []) as $k) {
            if (($k['kid'] ?? '') === $kid && ($k['kty'] ?? '') === 'RSA') {
                return kl_bridge_rsa_pem((string)kl_bridge_b64($k['n']), (string)kl_bridge_b64($k['e']));
            }
        }
    }
    return null;
}

/** Construye un PEM SubjectPublicKeyInfo a partir de módulo y exponente RSA. */
function kl_bridge_rsa_pem(string $n, string $e): string
{
    $int = function (string $x): string {
        if (ord($x[0]) > 0x7f) {
            $x = "\0" . $x;
        }
        return "\x02" . kl_bridge_der_len(strlen($x)) . $x;
    };
    $rsa = $int($n) . $int($e);
    $rsa = "\x30" . kl_bridge_der_len(strlen($rsa)) . $rsa;
    $bits = "\x03" . kl_bridge_der_len(strlen($rsa) + 1) . "\0" . $rsa;
    $alg = "\x30\x0d\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x01\x05\x00";
    $spki = "\x30" . kl_bridge_der_len(strlen($alg . $bits)) . $alg . $bits;
    return "-----BEGIN PUBLIC KEY-----\n" . chunk_split(base64_encode($spki), 64, "\n") . "-----END PUBLIC KEY-----\n";
}

function kl_bridge_der_len(int $len): string
{
    if ($len < 0x80) {
        return chr($len);
    }
    $out = '';
    while ($len > 0) {
        $out = chr($len & 0xff) . $out;
        $len >>= 8;
    }
    return chr(0x80 | strlen($out)) . $out;
}

function kl_bridge_role_id(string $role): ?int
{
    return [
        'manager' => 1, 'waiter' => 2, 'kitchen' => 3,
        'hostess' => 4, 'bar' => 5, 'cashier' => 6,
    ][strtolower($role)] ?? null;
}

/**
 * Escribe `users.session_token` si el `kl_sv` del token es >= al guardado.
 */
function kl_bridge_sync_token(mysqli $conn, int $userId, int $sv, string $sessionToken): bool
{
    $stmt = $conn->prepare('SELECT session_token FROM users WHERE id = ?');
    $stmt->bind_param('i', $userId);
    $stmt->execute();
    $row = $stmt->get_result()->fetch_assoc();
    $stmt->close();
    if (!$row) {
        return false;
    }
    $current = (string)($row['session_token'] ?? '');
    if ($current === $sessionToken) {
        return true;
    }
    if (preg_match('/^kl:(\d+):/', $current, $m) && (int)$m[1] > $sv) {
        return false; // hay un login más reciente
    }
    $stmt = $conn->prepare('UPDATE users SET session_token = ? WHERE id = ?');
    $stmt->bind_param('si', $sessionToken, $userId);
    $ok = $stmt->execute();
    $stmt->close();
    return $ok;
}
