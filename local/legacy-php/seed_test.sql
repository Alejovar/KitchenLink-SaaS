USE KitchenLink;
-- El dump contiene usuarios históricos. Se eliminan en la BD efímera de pruebas.
DELETE FROM login_attempts;
DELETE FROM users;
INSERT INTO users (id, user, password, name, rol_id, session_token, status) VALUES
 (1,'gerente','$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK','Gabriela Gerente',1,NULL,'ACTIVO'),
 (2,'mesero1','$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK','Mario Mesero',2,NULL,'ACTIVO'),
 (3,'mesero2','$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK','Mónica Mesera',2,NULL,'ACTIVO'),
 (4,'cocina','$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK','Carlos Cocina',3,NULL,'ACTIVO'),
 (5,'barra','$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK','Bruno Barra',5,NULL,'ACTIVO'),
 (6,'caja','$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK','Camila Caja',6,NULL,'ACTIVO'),
 (7,'inactivo','$2y$10$6D.zUHJDC/dgwEmE69iOvOU94x8ZVpNiZJEv4lONSyQOEr6YX4MzK','Iván Inactivo',2,NULL,'INACTIVO');
INSERT INTO cash_shifts (user_id_opened, starting_cash, status) VALUES (6,1000.00,'OPEN');
