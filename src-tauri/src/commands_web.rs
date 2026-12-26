mod config;
mod data;
mod file_manager;
mod instances;
mod logs;
mod settings;
mod support;

use crate::{app_state::AppRuntime, web_command_security};
use serde_json::Value;
use tauri::AppHandle;

pub(crate) async fn handle_web_invoke(
    app: AppHandle,
    runtime: AppRuntime,
    command: String,
    args: Value,
    high_risk_confirmed: bool,
) -> Result<Value, String> {
    web_command_security::web_command_policy(&command)?
        .validate_confirmed(&command, high_risk_confirmed)?;

    match command.as_str() {
        "app_version" => support::to_json(env!("CARGO_PKG_VERSION")),
        "check_manager_update" => support::to_json(
            crate::manager_update::check_manager_update(
                app,
                support::optional_arg(&args, "refresh")?.unwrap_or(false),
            )
            .await?,
        ),
        "download_manager_update" => {
            crate::manager_update::download_manager_update(
                app,
                support::required_arg(&args, "tag")?,
            )
            .await?;
            Ok(Value::Null)
        }
        "open_manager_update" => {
            crate::manager_update::open_manager_update(app, support::required_arg(&args, "tag")?)
                .await?;
            Ok(Value::Null)
        }
        "get_asa_config_metadata" => settings::get_asa_config_metadata(),
        "ensure_storage_directories" => settings::ensure_storage_directories(&args),
        "check_steamcmd" => settings::check_steamcmd(&args),
        "install_steamcmd" => settings::install_steamcmd(&args).await,
        "get_settings" => settings::get_settings(&runtime),
        "save_settings" => settings::save_settings(&app, &runtime, &args),
        "list_web_security_bans" => settings::list_web_security_bans(&app),
        "get_web_acme_certificate_status" => settings::get_web_acme_certificate_status(&runtime),
        "unban_web_security_ip" => settings::unban_web_security_ip(&app, &args),
        "list_instances" => instances::list_instances(&runtime),
        "get_official_server_version" => {
            support::to_json(crate::server_version::official::get_official_server_version().await?)
        }
        "get_steam_build_status" => support::to_json(
            crate::server_version::steam::build_report(
                &runtime,
                support::optional_arg(&args, "refresh")?.unwrap_or(false),
            )
            .await?,
        ),
        "clear_startup_auto_update_skip_flags" => {
            instances::clear_startup_auto_update_skip_flags(&app, &runtime, &args)
        }
        "check_instance_port" => instances::check_instance_port(&runtime, &args),
        "suggest_instance_ports" => support::to_json(runtime.suggest_instance_ports()?),
        "create_instance" => instances::create_instance(&app, &runtime, &args),
        "duplicate_instance" => instances::duplicate_instance(&app, &runtime, &args),
        "read_server_directory_config" => config::read_server_directory_config(&runtime, &args),
        "list_host_directories" => config::list_host_directories(&runtime, &args),
        "list_host_network_interfaces" => {
            support::to_json(crate::host_network::list_host_network_interfaces().await?)
        }
        "get_instance_config" => config::get_instance_config(&runtime, &args),
        "get_instance_editor" => support::to_json(crate::instance_config_commands::editor_config(
            &runtime,
            &support::required_arg::<String>(&args, "instanceId")?,
        )?),
        "get_instance_mods" => config::get_instance_mods(&runtime, &args),
        "save_instance_config" => config::save_instance_config(&app, &runtime, &args),
        "batch_save_instance_config" => {
            support::to_json(crate::instance_config_commands::batch::save_for_runtime(
                &app,
                &runtime,
                support::required_arg(&args, "instanceIds")?,
                support::required_arg(&args, "patch")?,
            )?)
        }
        "apply_instance_config" => config::apply_instance_config(app, runtime, &args).await,
        "update_instance_mods" => config::update_instance_mods(&app, &runtime, &args),
        "check_mod_updates" => config::check_mod_updates(&args),
        "search_curseforge_mods" => config::search_curseforge_mods(&runtime, &args).await,
        "install_or_update_instance" => {
            instances::install_or_update_instance(app, runtime, &args).await
        }
        "enqueue_instance_updates" => {
            support::to_json(crate::commands::enqueue_instance_updates_for_runtime(
                &app,
                &runtime,
                support::required_arg(&args, "instanceIds")?,
            ))
        }
        "deploy_server_api" => support::to_json(
            crate::asa_server_api::deploy_for_runtime(
                &app,
                &runtime,
                &support::required_arg::<String>(&args, "instanceId")?,
            )
            .await?,
        ),
        "start_instance" => instances::start_instance(app, runtime, &args).await,
        "list_api_plugin_catalog" => support::to_json(
            crate::asa_server_api::plugins::list_api_plugin_catalog(support::required_arg(
                &args, "refresh",
            )?)
            .await?,
        ),
        "list_installed_api_plugins" => support::to_json(
            crate::asa_server_api::plugins::inventory(
                &runtime,
                &support::required_arg::<String>(&args, "instanceId")?,
            )
            .await?,
        ),
        "manage_api_plugin" => support::to_json(
            crate::asa_server_api::plugins::manage(
                &app,
                &runtime,
                &support::required_arg::<String>(&args, "instanceId")?,
                support::required_arg(&args, "action")?,
                false,
            )
            .await?,
        ),
        "batch_manage_api_plugin" => support::to_json(
            crate::asa_server_api::plugins::manage_batch(
                &app,
                &runtime,
                support::required_arg(&args, "targets")?,
                support::required_arg(&args, "action")?,
                false,
                true,
            )
            .await?,
        ),
        "stop_instance" => instances::stop_instance(app, runtime, &args),
        "restart_instance" => instances::restart_instance(app, runtime, &args).await,
        "refresh_instance_status" => {
            instances::refresh_instance_status(&app, &runtime, &args).await
        }
        "execute_rcon_command" => instances::execute_rcon_command(&app, &runtime, &args).await,
        "query_rcon_history" => support::to_json(crate::server_rcon::history(
            &runtime,
            &support::required_arg::<String>(&args, "instanceId")?,
            support::optional_arg(&args, "cursor")?.as_ref(),
            support::optional_arg(&args, "direction")?,
        )?),
        "clear_rcon_history" => {
            crate::server_rcon::clear_history(
                &runtime,
                &support::required_arg::<String>(&args, "instanceId")?,
            )?;
            Ok(Value::Null)
        }
        "query_logs" => logs::query_logs(&runtime, &args),
        "clear_logs" => logs::clear_logs(&app, &runtime),
        "clear_scoped_logs" => logs::clear_scoped_logs(&app, &runtime, &args),
        "create_backup" => data::create_backup(&app, &runtime, &args),
        "list_backups" => data::list_backups(&runtime, &args),
        "restore_backup" => data::restore_backup(&app, &runtime, &args),
        "export_instance_config_for_download" => {
            data::export_instance_config_for_download(&runtime, &args)
        }
        "export_cluster_for_download" => data::export_cluster_for_download(&runtime),
        "import_instance_config_upload" => {
            data::import_instance_config_upload(&app, &runtime, &args)
        }
        "preview_profile_import" => support::to_json(
            crate::profile_import::preview_for_runtime(
                runtime,
                support::required_arg(&args, "files")?,
                false,
            )
            .await?,
        ),
        "import_profiles" => support::to_json(
            crate::profile_import::apply_for_runtime(
                app,
                runtime,
                support::required_arg(&args, "files")?,
                false,
                support::required_arg(&args, "decisions")?,
            )
            .await?,
        ),
        "list_instance_files" => file_manager::list_instance_files(&runtime, &args),
        "create_instance_file_entry" => file_manager::create_instance_file_entry(&runtime, &args),
        "rename_instance_file_entry" => file_manager::rename_instance_file_entry(&runtime, &args),
        "copy_instance_file_entry" => file_manager::copy_instance_file_entry(&runtime, &args),
        "delete_instance_file_entry" => file_manager::delete_instance_file_entry(&runtime, &args),
        "delete_instance" => instances::delete_instance(&app, &runtime, &args),
        _ => Err(format!("未知 Web API 命令：{command}")),
    }
}
