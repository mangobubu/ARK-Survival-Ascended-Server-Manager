use crate::{
    app_state::AppRuntime, ark_config::asa_server_executable, asa_server_api::ApiInstallation,
    models::ServerInstance, server_version::with_current_server_version,
};
use std::path::{Path, PathBuf};

impl AppRuntime {
    pub(crate) fn api_package_cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache/asa-server-api")
    }

    pub(crate) fn invalidate_server_version(&self, install_path: &Path) {
        self.server_versions.invalidate_directory(install_path);
        self.api_versions.invalidate_directory(install_path);
    }

    pub(crate) fn with_instance_details(&self, instance: ServerInstance) -> ServerInstance {
        let server = asa_server_executable(Path::new(&instance.install_path));
        let api = ApiInstallation::detect(&server);
        let mut instance = with_current_server_version(instance, &self.server_versions);
        if let Err(error) = self.check_recovery(&instance.id) {
            instance.status = crate::models::ServerStatus::Error;
            instance.last_error = Some(error);
        }
        #[cfg(windows)]
        {
            instance.memory_usage_bytes = self.instance_memory_usage_bytes(&instance, &server);
        }
        instance.server_api_installed = Some(api != ApiInstallation::Missing);
        instance.server_api_version = if api.ready() {
            self.api_versions
                .read(&server, &self.api_package_cache_dir())
        } else {
            None
        };
        instance
    }

    #[cfg(windows)]
    pub(crate) fn instance_memory_usage_bytes(
        &self,
        instance: &ServerInstance,
        server: &Path,
    ) -> Option<u64> {
        use crate::models::ServerStatus;
        if matches!(
            instance.status,
            ServerStatus::Stopped
                | ServerStatus::Queued
                | ServerStatus::Updating
                | ServerStatus::Error
        ) {
            return None;
        }
        let pid = instance.pid?;
        if let Some(process) = self.lock_processes().ok()?.get(&instance.id) {
            if process.handle.id() != Some(pid) {
                return None;
            }
            return process.working_set_bytes();
        }
        crate::asa_server_process::recovered_working_set_bytes(pid, server)
    }

    pub fn list_instances(&self) -> Result<Vec<ServerInstance>, String> {
        Ok(self.read_state()?.instances.clone())
    }

    pub fn get_instance(&self, instance_id: &str) -> Result<ServerInstance, String> {
        self.read_state()?
            .instances
            .iter()
            .find(|instance| instance.id == instance_id)
            .cloned()
            .ok_or_else(|| format!("未找到服务器实例：{instance_id}"))
    }
}
