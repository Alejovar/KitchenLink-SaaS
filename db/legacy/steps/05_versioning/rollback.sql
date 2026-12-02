CALL kl_drop_index('users', 'uq_users_cognito_sub');
CALL kl_drop_col('users', 'pin_hash');
CALL kl_drop_col('users', 'cognito_sub');
CALL kl_drop_col('cash_shifts', 'version');
CALL kl_drop_col('orders', 'version');
CALL kl_drop_col('restaurant_tables', 'version');
