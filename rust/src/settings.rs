use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
}

impl BoardSettings {
    pub fn settings_path(data_dir: &Path) -> PathBuf {
        data_dir.join("settings.json")
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = Self::settings_path(data_dir);
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(raw.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(data_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
        let path = Self::settings_path(data_dir);
        let tmp = path.with_extension("json.tmp");
        let body = serde_json::to_string_pretty(self)
            .map_err(|e| format!("序列化设置失败: {e}"))?;
        fs::write(&tmp, &body).map_err(|e| format!("写入设置失败: {e}"))?;
        if fs::rename(&tmp, &path).is_err() {
            fs::write(&path, &body).map_err(|e| format!("覆盖设置失败: {e}"))?;
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    }

    pub fn effective_daily_dir(
        &self,
        data_dir: &Path,
        cli_or_env_dir: Option<&Path>,
    ) -> PathBuf {
        if let Some(custom) = self.daily_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return PathBuf::from(custom);
        }
        if let Some(fallback) = cli_or_env_dir {
            return fallback.to_path_buf();
        }
        data_dir.join("daily")
    }

    pub fn effective_calendar_account(&self) -> String {
        self.calendar_account
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("primary")
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn saves_loads_and_resolves_daily_dir_priority() {
        let base = env::temp_dir().join(format!("daily_board_settings_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let default_s = BoardSettings::load(&base);
        assert_eq!(default_s.effective_daily_dir(&base, None), base.join("daily"));
        assert_eq!(default_s.effective_calendar_account(), "primary");

        let custom = BoardSettings {
            daily_dir: Some(base.join("obsidian-daily").to_string_lossy().into_owned()),
            calendar_account: Some("work@example.com".to_string()),
            proxy_url: Some("http://127.0.0.1:7890".to_string()),
        };
        custom.save(&base).unwrap();

        let loaded = BoardSettings::load(&base);
        assert_eq!(
            loaded.effective_daily_dir(&base, Some(&base.join("ignored"))),
            base.join("obsidian-daily")
        );
        assert_eq!(loaded.effective_calendar_account(), "work@example.com");
        assert_eq!(loaded.proxy_url.as_deref(), Some("http://127.0.0.1:7890"));

        let _ = fs::remove_dir_all(&base);
    }
}
