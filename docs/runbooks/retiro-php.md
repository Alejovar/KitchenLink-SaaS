# Retiro de PHP

Por cada ola, exigir contratos de oro revisados, pruebas E2E, métricas de 5xx/latencia, equivalencia de datos, permisos, rollback y firma del responsable de negocio. Revisar especialmente caja, tickets impresos, biometría y puentes de sesión.

1. Inventariar rutas aún atendidas por `$default` y verificar que cada alias `/src/api/...php` tiene dueño Rust. Usar logs de API Gateway y PHP para detectar tráfico residual.
2. Ensayar el apagado de `$default` en staging y ejecutar todas las rutas, páginas y flujos. Mantener snapshot y artefacto previo.
3. En ventana aprobada, apagar `$default`, proteger o retirar el origen PHP y observar errores; volver a la ruta anterior si hay tráfico legítimo no migrado.
4. Retirar `legacy-bridge/` (quitar `auto_prepend_file`), dejar de definir `KL_LEGACY_BRIDGE_TENANT` en kl-directory (la PWA deja de escribir la cookie `kl_id_token`) e invalidar las sesiones antiguas.
5. Aplicar `db/legacy/migrate.sh up 07_finalize_after_php` solo después del corte y respaldo; comprobar que Rust sigue operando sin DEFAULT del piloto.
