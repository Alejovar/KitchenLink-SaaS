# Matriz de permisos

Fuente: `crates/kl-authz/src/lib.rs`, función `role_has`. `✓` significa permiso base; `OrderAdvanced` del mesero exige además grant de gerente vigente. El superadmin pertenece al tenant de plataforma.

| Permiso | manager | waiter | kitchen | bar | cashier | hostess | superadmin |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| MenuRead | ✓ | ✓ | ✓ | ✓ | ✓ | — | — |
| TablesRead | ✓ | ✓ | — | — | ✓ | ✓ | — |
| TableOpen | ✓ | ✓ | — | — | — | — | — |
| TableLock | ✓ | ✓ | — | — | — | — | — |
| OrderSend | ✓ | ✓ | — | — | — | — | — |
| OrderAdvanced | ✓ | ✓ | — | — | — | — | — |
| PendingOrders | ✓ | ✓ | — | — | — | — | — |
| StationOperate | ✓ | — | ✓ | ✓ | — | — | — |
| CashierOperate | ✓ | — | — | — | ✓ | — | — |
| ShiftManage | ✓ | — | — | — | ✓ | — | — |
| MenuManage | ✓ | — | — | — | — | — | — |
| UsersManage | ✓ | — | — | — | — | — | — |
| ReportsView | ✓ | — | — | — | — | — | — |
| WasteManage | ✓ | — | — | — | — | — | — |
| ReservationsManage | ✓ | — | — | — | — | ✓ | — |
| AttendanceView | ✓ | — | — | — | — | — | — |
| FaceEnroll | ✓ | — | — | — | — | — | — |
| BillingManage | ✓ | — | — | — | — | — | — |
| AuditView | ✓ | — | — | — | — | — | ✓ |
| PlatformAdmin | — | — | — | — | — | — | ✓ |

La autorización por fila se aplica además del permiso: mesero solo sobre mesas asignadas, cocina/barra solo en su área, y cada consulta de negocio se limita a tenant y sucursal. El gerente puede consultar estaciones adicionales; superadmin no entra a estaciones de restaurante.
