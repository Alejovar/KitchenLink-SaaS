-- KitchenLink SaaS — esquema consolidado (GENERADO por db/build_schema.sh; no editar a mano).
-- Equivale a: esquema PHP + db/legacy pasos 01..07. MySQL 8 / Aurora MySQL 3.
SET NAMES utf8mb4;
SET FOREIGN_KEY_CHECKS = 0;

DROP TABLE IF EXISTS `attendance_records`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `attendance_records` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `user_id` int NOT NULL,
  `type` enum('ENTRADA','SALIDA') COLLATE utf8mb4_unicode_ci NOT NULL,
  `method` enum('FACIAL','MANUAL') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'FACIAL',
  `timestamp` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `comment` varchar(500) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  PRIMARY KEY (`id`),
  KEY `idx_user_date` (`user_id`,`timestamp`),
  KEY `ix_attendance_records_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_att_tenant_user` (`tenant_id`,`user_id`,`timestamp`),
  CONSTRAINT `fk_attendance_user` FOREIGN KEY (`user_id`) REFERENCES `users` (`id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `audit_chain_heads`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `audit_chain_heads` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '0',
  `last_hash` char(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `updated_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`tenant_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `audit_log`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `audit_log` (
  `id` bigint NOT NULL AUTO_INCREMENT,
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL,
  `actor_user_id` bigint DEFAULT NULL,
  `action` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `entity` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `entity_id` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `details` json NOT NULL,
  `created_at` varchar(32) COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'UTC con microsegundos; forma parte del hash',
  `prev_hash` char(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `hash` char(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  PRIMARY KEY (`id`),
  KEY `ix_audit_tenant` (`tenant_id`,`id`),
  KEY `ix_audit_action` (`tenant_id`,`action`,`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
/*!50003 SET @saved_cs_client      = @@character_set_client */ ;
/*!50003 SET @saved_cs_results     = @@character_set_results */ ;
/*!50003 SET @saved_col_connection = @@collation_connection */ ;
/*!50003 SET character_set_client  = utf8mb4 */ ;
/*!50003 SET character_set_results = utf8mb4 */ ;
/*!50003 SET collation_connection  = utf8mb4_0900_ai_ci */ ;
/*!50003 SET @saved_sql_mode       = @@sql_mode */ ;
/*!50003 SET sql_mode              = 'ONLY_FULL_GROUP_BY,STRICT_TRANS_TABLES,NO_ZERO_IN_DATE,NO_ZERO_DATE,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION' */ ;
DELIMITER ;;
/*!50003 CREATE*/ /*!50017 */ /*!50003 TRIGGER `trg_audit_no_update` BEFORE UPDATE ON `audit_log` FOR EACH ROW SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'audit_log es inmutable' */;;
DELIMITER ;
/*!50003 SET sql_mode              = @saved_sql_mode */ ;
/*!50003 SET character_set_client  = @saved_cs_client */ ;
/*!50003 SET character_set_results = @saved_cs_results */ ;
/*!50003 SET collation_connection  = @saved_col_connection */ ;
/*!50003 SET @saved_cs_client      = @@character_set_client */ ;
/*!50003 SET @saved_cs_results     = @@character_set_results */ ;
/*!50003 SET @saved_col_connection = @@collation_connection */ ;
/*!50003 SET character_set_client  = utf8mb4 */ ;
/*!50003 SET character_set_results = utf8mb4 */ ;
/*!50003 SET collation_connection  = utf8mb4_0900_ai_ci */ ;
/*!50003 SET @saved_sql_mode       = @@sql_mode */ ;
/*!50003 SET sql_mode              = 'ONLY_FULL_GROUP_BY,STRICT_TRANS_TABLES,NO_ZERO_IN_DATE,NO_ZERO_DATE,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION' */ ;
DELIMITER ;;
/*!50003 CREATE*/ /*!50017 */ /*!50003 TRIGGER `trg_audit_no_delete` BEFORE DELETE ON `audit_log` FOR EACH ROW SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'audit_log es inmutable' */;;
DELIMITER ;
/*!50003 SET sql_mode              = @saved_sql_mode */ ;
/*!50003 SET character_set_client  = @saved_cs_client */ ;
/*!50003 SET character_set_results = @saved_cs_results */ ;
/*!50003 SET collation_connection  = @saved_col_connection */ ;
DROP TABLE IF EXISTS `bar_production_history`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `bar_production_history` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `original_detail_id` int NOT NULL COMMENT 'El ID del registro original en `order_details`',
  `order_id` int NOT NULL,
  `table_number` int NOT NULL COMMENT 'El número de la mesa donde se ordenó',
  `batch_timestamp` timestamp NOT NULL COMMENT 'Agrupa los ítems enviados juntos en la misma comanda',
  `service_time` int NOT NULL COMMENT 'El tiempo de servicio (1, 2, 3...) para agrupar en la comanda',
  `server_name` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'El nombre del mesero que tomó la orden',
  `product_name` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'El nombre del producto en el momento del pedido',
  `modifier_name` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'Nombre del modificador seleccionado',
  `quantity` int NOT NULL,
  `special_notes` text COLLATE utf8mb4_unicode_ci,
  `timestamp_added` datetime NOT NULL COMMENT 'Hora en que el cliente pidió el producto',
  `timestamp_completed` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT 'Hora en que se marcó como LISTO',
  PRIMARY KEY (`id`),
  KEY `idx_completed_date` (`timestamp_completed`),
  KEY `ix_bar_production_history_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_bph_tenant_time` (`tenant_id`,`branch_id`,`timestamp_completed`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `billing_events`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `billing_events` (
  `stripe_event_id` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL,
  `type` varchar(128) COLLATE utf8mb4_unicode_ci NOT NULL,
  `target_tenant_id` char(36) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `received_at` datetime NOT NULL,
  `processed_at` datetime DEFAULT NULL,
  `payload_hash` char(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  PRIMARY KEY (`stripe_event_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `biometric_consents`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `biometric_consents` (
  `id` bigint NOT NULL AUTO_INCREMENT,
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL,
  `user_id` int NOT NULL,
  `notice_version` varchar(32) COLLATE utf8mb4_unicode_ci NOT NULL,
  `accepted` tinyint(1) NOT NULL,
  `recorded_by` int DEFAULT NULL,
  `recorded_at` datetime NOT NULL,
  `revoked_at` datetime DEFAULT NULL,
  `evidence_hash` char(64) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'hash del documento firmado, si existe',
  PRIMARY KEY (`id`),
  KEY `ix_consent_user` (`tenant_id`,`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `branches`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `branches` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL,
  `name` varchar(150) COLLATE utf8mb4_unicode_ci NOT NULL,
  `timezone` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'America/Mexico_City',
  `is_active` tinyint(1) NOT NULL DEFAULT '1',
  `created_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `cash_shifts`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `cash_shifts` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `shift_id` int NOT NULL AUTO_INCREMENT,
  `user_id_opened` int NOT NULL COMMENT 'ID del cajero/gerente que abrió',
  `start_time` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT 'Hora de apertura',
  `end_time` timestamp NULL DEFAULT NULL COMMENT 'Hora de cierre',
  `starting_cash` decimal(10,2) NOT NULL COMMENT 'Fondo de caja inicial',
  `ending_cash` decimal(10,2) DEFAULT NULL COMMENT 'Efectivo contado al cerrar',
  `status` enum('OPEN','CLOSED') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'OPEN',
  `version` int NOT NULL DEFAULT '0',
  PRIMARY KEY (`shift_id`),
  KEY `fk_shift_user` (`user_id_opened`),
  KEY `ix_cash_shifts_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_shift_status` (`tenant_id`,`branch_id`,`status`),
  CONSTRAINT `fk_shift_user` FOREIGN KEY (`user_id_opened`) REFERENCES `users` (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `event_outbox`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `event_outbox` (
  `id` bigint NOT NULL AUTO_INCREMENT,
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL,
  `event_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `event_type` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `source` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `detail` json NOT NULL,
  `created_at` datetime(3) NOT NULL,
  `published_at` datetime(3) DEFAULT NULL,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uq_outbox_event` (`event_id`),
  KEY `ix_outbox_pending` (`published_at`,`created_at`),
  KEY `ix_outbox_tenant` (`tenant_id`,`event_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `face_templates`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `face_templates` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL,
  `user_id` int NOT NULL,
  `ciphertext` varbinary(4096) NOT NULL COMMENT 'AES-256-GCM del descriptor (128 f32)',
  `nonce` varbinary(12) NOT NULL,
  `key_version` int NOT NULL,
  `created_at` datetime NOT NULL,
  `expires_at` datetime DEFAULT NULL COMMENT 'retención: baja del empleado + N días',
  PRIMARY KEY (`tenant_id`,`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `feature_flags`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `feature_flags` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '0',
  `flag` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `enabled` tinyint(1) NOT NULL,
  `updated_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`tenant_id`,`flag`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `idempotency_keys`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `idempotency_keys` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `idem_key` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `endpoint` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `request_hash` char(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `status` enum('IN_PROGRESS','DONE') COLLATE utf8mb4_unicode_ci NOT NULL,
  `response_status` int DEFAULT NULL,
  `response_body` json DEFAULT NULL,
  `created_at` datetime NOT NULL,
  PRIMARY KEY (`tenant_id`,`idem_key`),
  KEY `ix_idem_created` (`created_at`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `kitchen_production_history`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `kitchen_production_history` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `original_detail_id` int NOT NULL COMMENT 'El ID del registro original en `order_details`',
  `order_id` int NOT NULL,
  `table_number` int NOT NULL COMMENT 'El número de la mesa donde se ordenó',
  `batch_timestamp` timestamp NOT NULL COMMENT 'Agrupa los ítems enviados juntos en la misma comanda',
  `service_time` int NOT NULL COMMENT 'El tiempo de servicio (1, 2, 3...) para agrupar en la comanda',
  `server_name` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'El nombre del mesero que tomó la orden',
  `product_name` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'El nombre del producto en el momento del pedido',
  `modifier_name` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'Nombre del modificador seleccionado',
  `quantity` int NOT NULL,
  `special_notes` text COLLATE utf8mb4_unicode_ci,
  `timestamp_added` datetime NOT NULL COMMENT 'Hora en que el cliente pidió el platillo',
  `timestamp_completed` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT 'Hora en que se marcó como LISTO',
  PRIMARY KEY (`id`),
  KEY `idx_completed_date` (`timestamp_completed`),
  KEY `ix_kitchen_production_history_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_kph_tenant_time` (`tenant_id`,`branch_id`,`timestamp_completed`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `login_attempts`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `login_attempts` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `ip_address` varchar(45) COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'Dirección IP del atacante',
  `username` varchar(25) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'Nombre de usuario intentado (si se conoce)',
  `device_identifier` varchar(64) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `attempt_time` datetime NOT NULL COMMENT 'Momento del intento fallido',
  PRIMARY KEY (`id`),
  KEY `idx_ip_time` (`ip_address`,`attempt_time`),
  KEY `ix_login_attempts_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `menu_categories`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `menu_categories` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `category_id` int NOT NULL AUTO_INCREMENT,
  `category_name` varchar(100) COLLATE utf8mb4_unicode_ci NOT NULL,
  `display_order` int NOT NULL DEFAULT '0',
  `preparation_area` enum('COCINA','BARRA') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'COCINA',
  PRIMARY KEY (`category_id`),
  UNIQUE KEY `uq_cat_tenant_name` (`tenant_id`,`category_name`),
  KEY `ix_menu_categories_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `modifier_groups`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `modifier_groups` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `group_id` int NOT NULL AUTO_INCREMENT,
  `group_name` varchar(100) COLLATE utf8mb4_unicode_ci NOT NULL,
  `selection_type` varchar(20) COLLATE utf8mb4_unicode_ci DEFAULT 'SINGLE',
  PRIMARY KEY (`group_id`),
  KEY `ix_modifier_groups_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `modifiers`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `modifiers` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `modifier_id` int NOT NULL AUTO_INCREMENT,
  `group_id` int NOT NULL,
  `modifier_name` varchar(100) COLLATE utf8mb4_unicode_ci NOT NULL,
  `modifier_price` decimal(10,2) DEFAULT '0.00',
  `is_active` tinyint(1) NOT NULL DEFAULT '1' COMMENT '1=Disponible, 0=Agotado',
  `stock_quantity` int DEFAULT NULL COMMENT 'NULL=Infinito, Número=Cuenta regresiva',
  PRIMARY KEY (`modifier_id`),
  KEY `FK_OptionGroup` (`group_id`),
  KEY `ix_modifiers_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `order_details`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `order_details` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `detail_id` int NOT NULL AUTO_INCREMENT,
  `order_id` int NOT NULL,
  `product_id` int NOT NULL,
  `quantity` int NOT NULL,
  `price_at_order` decimal(10,2) NOT NULL,
  `special_notes` mediumtext COLLATE utf8mb4_unicode_ci,
  `item_status` enum('PENDIENTE','EN_PREPARACION','LISTO','COMPLETADO','CANCELADO') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'PENDIENTE',
  `modifier_id` int DEFAULT NULL,
  `added_at` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `lote_id` int DEFAULT NULL,
  `batch_timestamp` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `is_cancelled` tinyint(1) NOT NULL DEFAULT '0' COMMENT 'Indica si el ítem fue cancelado (true) o no (false).',
  `cancellation_reason` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'Razón por la que el ítem fue marcado como cancelado.',
  `completed_at` timestamp NULL DEFAULT NULL COMMENT 'Timestamp cuando el ítem fue marcado como LISTO por Cocina/Barra.',
  `preparation_area` enum('COCINA','BARRA') COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'Área de preparación determinada por la categoría del producto.',
  `service_time` int NOT NULL DEFAULT '1' COMMENT 'Secuencia de servicio (tiempo) para agrupar ítems en la comanda. Por defecto es 1.',
  `notified_waiter` tinyint(1) NOT NULL DEFAULT '0' COMMENT 'FALSE=No notificado, TRUE=Ya notificado al mesero',
  `is_waste` tinyint(1) NOT NULL DEFAULT '0' COMMENT '1 = cancelado como merma por gerente',
  `waste_reason` enum('expired','kitchen_error','waiter_error','damaged','other') COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'Motivo de la merma',
  `waste_price` decimal(10,2) DEFAULT NULL COMMENT 'Precio real del producto al momento de la merma',
  `waste_recorded_by` int DEFAULT NULL COMMENT 'FK al gerente que registró la merma',
  `waste_recorded_at` datetime DEFAULT NULL COMMENT 'Timestamp de cuando se marcó como merma',
  PRIMARY KEY (`detail_id`),
  KEY `FK_DetailOrder` (`order_id`),
  KEY `FK_DetailProduct` (`product_id`),
  KEY `FK_DetailModifier` (`modifier_id`),
  KEY `idx_waste` (`is_waste`,`waste_recorded_at`),
  KEY `ix_order_details_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_od_station` (`tenant_id`,`branch_id`,`preparation_area`,`item_status`,`is_cancelled`),
  KEY `ix_od_order` (`tenant_id`,`order_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `orders`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `orders` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `order_id` int NOT NULL AUTO_INCREMENT,
  `table_id` int NOT NULL,
  `server_id` int NOT NULL,
  `order_time` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `status` varchar(50) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'PENDING',
  `total` decimal(10,2) NOT NULL DEFAULT '0.00' COMMENT 'El total calculado de la orden',
  `version` int NOT NULL DEFAULT '0',
  PRIMARY KEY (`order_id`),
  KEY `FK_OrderTable` (`table_id`),
  KEY `FK_OrderServer` (`server_id`),
  KEY `ix_orders_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_orders_table_status` (`tenant_id`,`table_id`,`status`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `platform_audit_log`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `platform_audit_log` (
  `id` bigint NOT NULL AUTO_INCREMENT,
  `actor` varchar(128) COLLATE utf8mb4_unicode_ci NOT NULL,
  `action` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL,
  `target_tenant_id` char(36) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `details` json NOT NULL,
  `created_at` datetime(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
  PRIMARY KEY (`id`),
  KEY `ix_paudit_tenant` (`target_tenant_id`,`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `products`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `products` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `product_id` int NOT NULL AUTO_INCREMENT,
  `name` varchar(100) COLLATE utf8mb4_unicode_ci NOT NULL,
  `price` decimal(10,2) NOT NULL,
  `category_id` int NOT NULL,
  `is_available` tinyint(1) DEFAULT '1',
  `modifier_group_id` int DEFAULT NULL,
  `stock_quantity` int DEFAULT NULL COMMENT 'NULL = Infinito, Número = Cantidad disponible',
  PRIMARY KEY (`product_id`),
  KEY `FK_ProductCategory` (`category_id`),
  KEY `FK_ProductModifierGroup` (`modifier_group_id`),
  KEY `ix_products_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_products_cat` (`tenant_id`,`category_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `report_jobs`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `report_jobs` (
  `job_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL,
  `requested_by` int NOT NULL,
  `kind` varchar(32) COLLATE utf8mb4_unicode_ci NOT NULL,
  `params` json NOT NULL,
  `status` enum('QUEUED','RUNNING','DONE','FAILED') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'QUEUED',
  `s3_key` varchar(512) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `error` varchar(500) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `created_at` datetime NOT NULL,
  `finished_at` datetime DEFAULT NULL,
  PRIMARY KEY (`job_id`),
  KEY `ix_jobs_tenant` (`tenant_id`,`created_at`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `reservation_tables`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `reservation_tables` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `reservation_id` int NOT NULL,
  `table_id` int NOT NULL,
  PRIMARY KEY (`reservation_id`,`table_id`),
  KEY `fk_rt_tables` (`table_id`),
  KEY `ix_reservation_tables_tenant` (`tenant_id`,`branch_id`),
  CONSTRAINT `fk_rt_reservations` FOREIGN KEY (`reservation_id`) REFERENCES `reservations` (`id`) ON DELETE CASCADE,
  CONSTRAINT `fk_rt_tables` FOREIGN KEY (`table_id`) REFERENCES `tables` (`id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `reservations`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `reservations` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `hostess_id` int DEFAULT NULL,
  `customer_name` varchar(150) COLLATE utf8mb4_unicode_ci NOT NULL,
  `customer_phone` varchar(20) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `reservation_date` date NOT NULL,
  `reservation_time` time NOT NULL,
  `number_of_people` int NOT NULL,
  `special_requests` text COLLATE utf8mb4_unicode_ci,
  `created_at` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `fk_reservations_users` (`hostess_id`),
  KEY `idx_reservation_date` (`reservation_date`),
  KEY `ix_reservations_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_res_tenant_date` (`tenant_id`,`branch_id`,`reservation_date`),
  CONSTRAINT `fk_reservations_users` FOREIGN KEY (`hostess_id`) REFERENCES `users` (`id`) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `reservations_history`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `reservations_history` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `original_reservation_id` int NOT NULL,
  `hostess_id` int DEFAULT NULL,
  `table_id` int DEFAULT NULL,
  `customer_name` varchar(150) COLLATE utf8mb4_unicode_ci NOT NULL,
  `customer_phone` varchar(20) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `reservation_date` date NOT NULL,
  `reservation_time` time NOT NULL,
  `number_of_people` int NOT NULL,
  `special_requests` text COLLATE utf8mb4_unicode_ci,
  `created_at` timestamp NULL DEFAULT NULL,
  `archived_at` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `final_status` enum('completada','cancelada','no-show') COLLATE utf8mb4_unicode_ci NOT NULL,
  PRIMARY KEY (`id`),
  KEY `ix_reservations_history_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `restaurant_tables`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `restaurant_tables` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `table_id` int NOT NULL AUTO_INCREMENT,
  `table_number` int NOT NULL,
  `assigned_server_id` int NOT NULL,
  `client_count` int NOT NULL,
  `occupied_at` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `pre_bill_status` enum('ACTIVE','REQUESTED') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'ACTIVE' COMMENT 'Estado de la ocupación: ACTIVE=en curso, REQUESTED=cuenta solicitada.',
  `locked_by` int DEFAULT NULL COMMENT 'ID del usuario que está editando actualmente la mesa',
  `locked_at` timestamp NULL DEFAULT NULL COMMENT 'Momento exacto en que inició la edición',
  `version` int NOT NULL DEFAULT '0',
  PRIMARY KEY (`table_id`),
  UNIQUE KEY `uq_rt_tenant_table` (`tenant_id`,`branch_id`,`table_number`),
  KEY `FK_ServerAssignment` (`assigned_server_id`),
  KEY `fk_table_lock_user` (`locked_by`),
  KEY `ix_restaurant_tables_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_rt_server` (`tenant_id`,`branch_id`,`assigned_server_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `roles`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `roles` (
  `id` int NOT NULL AUTO_INCREMENT,
  `rol_name` varchar(50) COLLATE utf8mb4_unicode_ci NOT NULL,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uq_rol_name` (`rol_name`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `sales_history`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `sales_history` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `sale_id` int NOT NULL AUTO_INCREMENT COMMENT 'Número de movimiento único para el ticket',
  `original_order_id` int NOT NULL,
  `table_number` int NOT NULL,
  `client_count` int NOT NULL COMMENT 'Número de personas en la mesa',
  `server_name` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL,
  `cashier_id` int DEFAULT NULL COMMENT 'ID del usuario (cajero) que procesó el pago',
  `time_occupied` timestamp NOT NULL COMMENT 'Hora en que se ocupó la mesa',
  `payment_time` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT 'Hora en que se pagó la cuenta',
  `subtotal` decimal(10,2) NOT NULL,
  `tax_amount` decimal(10,2) NOT NULL,
  `discount_amount` decimal(10,2) DEFAULT '0.00',
  `tip_amount_card` decimal(10,2) DEFAULT '0.00' COMMENT 'Propina pagada con tarjeta',
  `grand_total` decimal(10,2) NOT NULL COMMENT 'Monto final pagado por el cliente',
  `is_courtesy` tinyint(1) NOT NULL DEFAULT '0' COMMENT 'TRUE si toda la venta fue una cortesía, FALSE si no.',
  `payment_methods` longtext CHARACTER SET utf8mb4 COLLATE utf8mb4_bin COMMENT 'Un JSON que describe los métodos de pago, ej: [{"method": "Cash", "amount": 500}]',
  PRIMARY KEY (`sale_id`),
  KEY `ix_sales_history_tenant` (`tenant_id`,`branch_id`),
  KEY `ix_sales_time` (`tenant_id`,`branch_id`,`payment_time`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `sales_history_details`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `sales_history_details` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `sale_detail_id` int NOT NULL AUTO_INCREMENT,
  `sale_id` int NOT NULL,
  `product_name` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL,
  `modifier_name` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `quantity` int NOT NULL,
  `price_at_order` decimal(10,2) NOT NULL,
  `was_cancelled` tinyint(1) NOT NULL DEFAULT '0',
  `is_waste` tinyint(1) NOT NULL DEFAULT '0' COMMENT '1 = este ítem fue una merma',
  `waste_reason` varchar(50) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'Motivo de la merma',
  `waste_price` decimal(10,2) DEFAULT NULL COMMENT 'Precio real del producto para el reporte de mermas',
  PRIMARY KEY (`sale_detail_id`),
  KEY `idx_sale_id` (`sale_id`),
  KEY `fk_sale_history` (`sale_id`),
  KEY `ix_sales_history_details_tenant` (`tenant_id`,`branch_id`),
  CONSTRAINT `fk_sale_history` FOREIGN KEY (`sale_id`) REFERENCES `sales_history` (`sale_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `subscriptions`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `subscriptions` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '0',
  `stripe_customer_id` varchar(64) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `stripe_subscription_id` varchar(64) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `status` varchar(32) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'trialing',
  `plan` varchar(20) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'trial',
  `current_period_end` datetime DEFAULT NULL,
  `grace_until` datetime DEFAULT NULL,
  `updated_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`tenant_id`),
  KEY `ix_sub_stripe` (`stripe_subscription_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `tables`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `tables` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `table_name` varchar(50) COLLATE utf8mb4_unicode_ci NOT NULL,
  `status` enum('disponible','ocupado') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'disponible',
  `status_changed_at` timestamp NULL DEFAULT NULL,
  PRIMARY KEY (`id`),
  KEY `ix_tables_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `tenant_keys`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `tenant_keys` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '0',
  `purpose` varchar(32) COLLATE utf8mb4_unicode_ci NOT NULL,
  `key_version` int NOT NULL,
  `encrypted_data_key` varbinary(1024) NOT NULL,
  `kms_key_id` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL,
  `created_at` datetime NOT NULL,
  PRIMARY KEY (`tenant_id`,`purpose`,`key_version`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `tenants`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `tenants` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `slug` varchar(63) COLLATE utf8mb4_unicode_ci NOT NULL,
  `name` varchar(150) COLLATE utf8mb4_unicode_ci NOT NULL,
  `status` enum('PROVISIONING','ACTIVE','GRACE','SUSPENDED','DELETING','DELETED') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'PROVISIONING',
  `plan` varchar(20) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'trial',
  `cell` varchar(16) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'c1',
  `timezone` varchar(64) COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'America/Mexico_City',
  `owner_email` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `stripe_customer_id` varchar(64) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `created_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  `suspended_at` datetime DEFAULT NULL,
  `deleted_at` datetime DEFAULT NULL,
  PRIMARY KEY (`tenant_id`),
  UNIQUE KEY `uq_tenants_slug` (`slug`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `usage_counters`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `usage_counters` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '0',
  `period` char(7) COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'YYYY-MM',
  `metric` varchar(32) COLLATE utf8mb4_unicode_ci NOT NULL,
  `value` bigint NOT NULL DEFAULT '0',
  PRIMARY KEY (`tenant_id`,`period`,`metric`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `users`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `users` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `user` varchar(25) COLLATE utf8mb4_unicode_ci NOT NULL,
  `password` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL,
  `name` varchar(255) COLLATE utf8mb4_unicode_ci NOT NULL,
  `rol_id` int DEFAULT NULL,
  `status` enum('ACTIVO','INACTIVO') COLLATE utf8mb4_unicode_ci NOT NULL DEFAULT 'ACTIVO',
  `cognito_sub` varchar(64) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `pin_hash` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uq_users_tenant_user` (`tenant_id`,`user`),
  UNIQUE KEY `uq_users_cognito_sub` (`cognito_sub`),
  KEY `fk_users_roles` (`rol_id`),
  KEY `ix_users_tenant` (`tenant_id`,`branch_id`),
  CONSTRAINT `fk_users_roles` FOREIGN KEY (`rol_id`) REFERENCES `roles` (`id`) ON DELETE SET NULL ON UPDATE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `waiting_list`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `waiting_list` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `customer_name` varchar(150) COLLATE utf8mb4_unicode_ci NOT NULL,
  `number_of_people` int NOT NULL,
  `customer_phone` varchar(20) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `created_at` timestamp NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `ix_waiting_list_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
DROP TABLE IF EXISTS `waiting_list_history`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
CREATE TABLE `waiting_list_history` (
  `tenant_id` char(36) COLLATE utf8mb4_unicode_ci NOT NULL,
  `branch_id` int NOT NULL DEFAULT '1',
  `id` int NOT NULL AUTO_INCREMENT,
  `original_id` int NOT NULL,
  `customer_name` varchar(150) COLLATE utf8mb4_unicode_ci NOT NULL,
  `number_of_people` int NOT NULL,
  `customer_phone` varchar(20) COLLATE utf8mb4_unicode_ci DEFAULT NULL,
  `created_at` timestamp NOT NULL,
  `archived_at` timestamp NULL DEFAULT CURRENT_TIMESTAMP,
  `status` enum('seated','cancelled') COLLATE utf8mb4_unicode_ci NOT NULL COMMENT 'Indica si el cliente fue sentado o canceló.',
  `tables_assigned` varchar(255) COLLATE utf8mb4_unicode_ci DEFAULT NULL COMMENT 'Nombres de las mesas asignadas, separados por comas',
  PRIMARY KEY (`id`),
  KEY `ix_waiting_list_history_tenant` (`tenant_id`,`branch_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;



-- Catálogo global de roles (ids compatibles con el PHP).
INSERT INTO `roles` VALUES (6,'cajero'),(5,'encargado de barra'),(1,'gerente'),(4,'hostess'),(3,'jefe de cocina'),(2,'mesero'),(99,'superadmin');
SET FOREIGN_KEY_CHECKS = 1;
