output "http_url" {
  value = module.edge.http_url
}
output "ws_url" {
  value = module.edge.ws_url
}
output "frontend_bucket" {
  value = module.edge.frontend_bucket
}
output "frontend_distribution_id" {
  value = module.edge.frontend_distribution_id
}
output "frontend_domain" {
  value = module.edge.frontend_domain
}
output "data_bucket" {
  value = module.cell.bucket
}
output "user_pool_id" {
  value = module.cell.user_pool_id
}
output "client_id" {
  value = module.cell.client_id
}
output "gitlab_role_arns" {
  value = var.enable_ci_oidc && local.env == "dev" ? module.ci_oidc[0].role_arns : {}
}
output "db_cluster_arn" {
  value = module.cell.db_cluster_arn
}
output "db_secret_arn" {
  value = module.cell.db_secret_arn
}
output "directory_table" {
  value = module.cell.tables.directory
}
