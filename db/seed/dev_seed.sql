-- Datos de DESARROLLO/PRUEBAS. Nunca cargar en staging/prod.
-- Contraseña de todos los usuarios: test1234   PIN de gerente: 1234   (solo local)
-- Dos tenants para probar aislamiento: `demo` (completo) y `otro` (mínimo, mismos números de mesa).

SET NAMES utf8mb4;
SET @A = 'aaaaaaaa-0000-4000-8000-000000000001';
SET @B = 'bbbbbbbb-0000-4000-8000-000000000002';
SET @PW = '$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK';
SET @PIN = '$2y$10$ACUay4v8OeKZ4flqkyzSH.tId2xeAnHzPHhvYvEY9zZjLn7K.oLi.';

INSERT INTO tenants (tenant_id, slug, name, status, plan, cell) VALUES
  (@A, 'demo', 'Restaurante Demo', 'ACTIVE', 'pro', 'c1'),
  (@B, 'otro', 'Otro Restaurante', 'ACTIVE', 'starter', 'c1');
INSERT INTO branches (tenant_id, branch_id, name) VALUES (@A, 1, 'Matriz'), (@B, 1, 'Centro');
INSERT INTO subscriptions (tenant_id, status, plan) VALUES (@A, 'active', 'pro'), (@B, 'active', 'starter');

-- Usuarios (ids explícitos, iguales a local/legacy-php/seed_test.sql para los contratos de oro;
-- mismos nombres de usuario en ambos tenants a propósito).
INSERT INTO users (tenant_id, branch_id, id, user, password, name, rol_id, status, pin_hash) VALUES
  (@A, 1, 1, 'gerente',  @PW, 'Gabriela Gerente', 1, 'ACTIVO', @PIN),
  (@A, 1, 2, 'mesero1',  @PW, 'Mario Mesero',     2, 'ACTIVO', NULL),
  (@A, 1, 3, 'mesero2',  @PW, 'Mónica Mesera',    2, 'ACTIVO', NULL),
  (@A, 1, 4, 'cocina',   @PW, 'Carlos Cocina',    3, 'ACTIVO', NULL),
  (@A, 1, 5, 'barra',    @PW, 'Bruno Barra',      5, 'ACTIVO', NULL),
  (@A, 1, 6, 'caja',     @PW, 'Camila Caja',      6, 'ACTIVO', NULL),
  (@A, 1, 7, 'inactivo', @PW, 'Iván Inactivo',    2, 'INACTIVO', NULL),
  (@A, 1, 8, 'hostess',  @PW, 'Helena Hostess',   4, 'ACTIVO', NULL),
  (@B, 1, 101, 'gerente', @PW, 'Otro Gerente',    1, 'ACTIVO', @PIN),
  (@B, 1, 102, 'mesero1', @PW, 'Otro Mesero',     2, 'ACTIVO', NULL),
  (@B, 1, 103, 'cocina',  @PW, 'Otra Cocina',     3, 'ACTIVO', NULL),
  (@B, 1, 104, 'caja',    @PW, 'Otra Caja',       6, 'ACTIVO', NULL);

-- Menú del tenant demo (catálogo del restaurante original; sin datos personales).
INSERT INTO menu_categories (tenant_id, branch_id, category_id, category_name, display_order, preparation_area) VALUES
  (@A, 1, 1, 'Chilaquiles', 10, 'COCINA'),
  (@A, 1, 2, 'Otros Productos', 20, 'COCINA'),
  (@A, 1, 4, 'La Musa Mestiza', 40, 'COCINA'),
  (@A, 1, 7, 'Sorbitos de amor', 70, 'BARRA'),
  (@A, 1, 11, 'Amanecer frío', 95, 'BARRA');
INSERT INTO modifier_groups (tenant_id, branch_id, group_id, group_name, selection_type) VALUES
  (@A, 1, 1, 'Guiso a Elegir', 'SINGLE'),
  (@A, 1, 2, 'Temperatura', 'SINGLE');
INSERT INTO modifiers (tenant_id, branch_id, modifier_id, group_id, modifier_name, modifier_price, is_active, stock_quantity) VALUES
  (@A, 1, 24, 1, 'Chicharrón', 0.00, 1, 1),
  (@A, 1, 26, 1, 'Picadillo', 0.00, 1, NULL),
  (@A, 1, 27, 1, 'Queso en salsa', 15.00, 1, NULL),
  (@A, 1, 25, 1, 'Huevo en salsa', 0.00, 0, NULL),
  (@A, 1, 32, 2, 'Caliente', 0.00, 1, NULL),
  (@A, 1, 33, 2, 'Frío', 0.00, 1, NULL);
INSERT INTO products (tenant_id, branch_id, product_id, name, price, category_id, is_available, modifier_group_id, stock_quantity) VALUES
  (@A, 1, 115, 'Mi amor bonito', 228.00, 1, 1, NULL, NULL),
  (@A, 1, 116, 'Nativos', 219.00, 1, 1, NULL, NULL),
  (@A, 1, 117, 'Doña Susana', 216.00, 1, 0, NULL, NULL),
  (@A, 1, 119, 'La Chef', 219.00, 1, 1, NULL, 1),
  (@A, 1, 123, 'Ingrediente extra', 44.00, 2, 1, NULL, NULL),
  (@A, 1, 135, 'México lindo', 116.00, 4, 1, 1, NULL),
  (@A, 1, 136, 'La regia', 116.00, 4, 1, 1, 5),
  (@A, 1, 152, 'Olla Mestiza', 74.00, 7, 1, NULL, NULL),
  (@A, 1, 155, 'Americano', 87.00, 7, 1, NULL, 5),
  (@A, 1, 156, 'Chocomilk', 124.00, 7, 1, 2, NULL),
  (@A, 1, 168, 'Iced Latte', 134.00, 11, 1, NULL, NULL);

-- Menú mínimo del tenant `otro` (ids distintos; los PK son globales).
INSERT INTO menu_categories (tenant_id, branch_id, category_id, category_name, display_order, preparation_area) VALUES
  (@B, 1, 1001, 'Tacos', 10, 'COCINA'), (@B, 1, 1002, 'Bebidas', 20, 'BARRA');
INSERT INTO products (tenant_id, branch_id, product_id, name, price, category_id, is_available, modifier_group_id, stock_quantity) VALUES
  (@B, 1, 5001, 'Taco de pastor', 25.00, 1001, 1, NULL, NULL),
  (@B, 1, 5002, 'Agua de horchata', 35.00, 1002, 1, NULL, NULL);

-- Mesas físicas (reservaciones).
INSERT INTO tables (tenant_id, branch_id, id, table_name, status) VALUES
  (@A, 1, 1, 'Mesa 10', 'disponible'), (@A, 1, 2, 'Mesa 11', 'disponible'),
  (@A, 1, 3, 'Mesa 12', 'disponible'), (@A, 1, 4, 'Mesa 20', 'disponible'),
  (@B, 1, 101, 'Mesa 10', 'disponible');

-- Turno de caja abierto en demo (el tenant `otro` empieza con caja cerrada).
INSERT INTO cash_shifts (tenant_id, branch_id, shift_id, user_id_opened, start_time, starting_cash, status)
VALUES (@A, 1, 1, 6, UTC_TIMESTAMP(), 1000.00, 'OPEN');

-- Plataforma (superadmin): tenant nulo. Contraseña local: test1234
INSERT INTO tenants (tenant_id, slug, name, status, plan, cell) VALUES
  ('00000000-0000-0000-0000-000000000000', 'platform', 'Plataforma KitchenLink', 'ACTIVE', 'enterprise', 'platform');
INSERT INTO branches (tenant_id, branch_id, name) VALUES ('00000000-0000-0000-0000-000000000000', 1, 'Plataforma');
INSERT INTO users (tenant_id, branch_id, id, user, password, name, rol_id, status) VALUES
  ('00000000-0000-0000-0000-000000000000', 1, 900, 'ops', @PW, 'Operador Plataforma', 99, 'ACTIVO');
