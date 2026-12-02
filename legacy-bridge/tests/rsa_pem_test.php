<?php
// Verifica que kl_bridge_rsa_pem reconstruye la llave pública desde n/e de un JWK (modo Cognito).
// Uso: docker run --rm -v "$PWD/legacy-bridge":/b php:8.1-cli php /b/tests/rsa_pem_test.php
require __DIR__ . '/../kl_bridge.php';
$fails = 0;
foreach ([2048, 3072, 4096] as $bits) {
    $key = openssl_pkey_new(['private_key_bits' => $bits, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
    $d = openssl_pkey_get_details($key)['rsa'];
    $pem = kl_bridge_rsa_pem($d['n'], $d['e']);
    openssl_sign('payload', $sig, $key, OPENSSL_ALGO_SHA256);
    $ok = openssl_verify('payload', $sig, $pem, OPENSSL_ALGO_SHA256) === 1
        && openssl_verify('otro', $sig, $pem, OPENSSL_ALGO_SHA256) === 0;
    $fails += $ok ? 0 : 1;
    echo ($ok ? '✓' : '✗') . " RSA $bits\n";
}
exit($fails ? 1 : 0);
