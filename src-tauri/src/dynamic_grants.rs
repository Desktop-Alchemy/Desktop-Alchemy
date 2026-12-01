use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path, sync::Mutex};

pub(crate) const FILE: &str = "dynamic-page-grants.json";
const MAX_GRANTS: usize = 512;
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DynamicGrant {
    pub grant_id: uuid::Uuid,
    pub profile_id: String,
    pub page_id: String,
    pub plugin_id: String,
    pub template_id: String,
    pub auto_enter: bool,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct GrantFile {
    grants: Vec<DynamicGrant>,
}

impl GrantFile {
    fn validate(&self) -> Result<()> {
        ensure!(self.grants.len() <= MAX_GRANTS, "动态页面授权数量超过限制");
        let mut keys = HashSet::new();
        for grant in &self.grants {
            ensure!(
                !grant.grant_id.is_nil() && [&grant.profile_id, &grant.page_id].into_iter().all(|id| {
                    !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
                }) && keys.insert((&grant.profile_id, &grant.page_id)),
                "动态页面授权标识无效或重复"
            );
            crate::plugin_package::validate_id(&grant.plugin_id)?;
            ensure!(crate::widgets::identifier(&grant.template_id), "动态页面模板标识无效");
        }
        Ok(())
    }
}

fn read_locked(root: &Path) -> Result<GrantFile> {
    let path = root.join(FILE);
    match std::fs::metadata(&path) {
        Ok(metadata) => ensure!(metadata.len() <= 512 * 1024, "动态页面授权文件超过大小限制"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(GrantFile::default());
        }
        Err(error) => return Err(error.into()),
    }
    let data = std::fs::read(&path).context("无法读取动态页面授权")?;
    let file: GrantFile = serde_json::from_slice(&data).context("动态页面授权文件损坏")?;
    file.validate()?;
    Ok(file)
}

pub(crate) fn list(root: &Path) -> Result<Vec<DynamicGrant>> {
    let _guard = LOCK.lock().unwrap();
    Ok(read_locked(root)?.grants)
}

pub(crate) fn status(root: &Path, profile_id: &str, page_id: &str) -> Result<Option<DynamicGrant>> {
    Ok(list(root)?
        .into_iter()
        .find(|grant| grant.profile_id == profile_id && grant.page_id == page_id))
}

/// Compare the full validated file and persist before making grants visible to readers.
pub(crate) fn edit<T>(root: &Path, change: impl FnOnce(&mut Vec<DynamicGrant>) -> T) -> Result<T> {
    let _guard = LOCK.lock().unwrap();
    let mut file = read_locked(root)?;
    let previous = file.grants.clone();
    let result = change(&mut file.grants);
    if file.grants != previous {
        file.validate()?;
        crate::storage::save_json(root, FILE, &file).context("无法保存动态页面授权")?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_are_scoped_to_a_profile_and_deny_a_failed_replacement() {
        let root = std::env::temp_dir().join(format!("dynamic-grants-{}", uuid::Uuid::new_v4()));
        let grant = DynamicGrant {
            grant_id: uuid::Uuid::new_v4(),
            profile_id: "desk".into(),
            page_id: "call".into(),
            plugin_id: "test.dynamic".into(),
            template_id: "voice".into(),
            auto_enter: false,
        };
        edit(&root, |grants| grants.push(grant.clone())).unwrap();
        assert_eq!(status(&root, "desk", "call").unwrap(), Some(grant.clone()));
        assert!(status(&root, "other", "call").unwrap().is_none());
        assert!(edit(&root, |grants| grants.push(grant.clone())).is_err());
        assert_eq!(list(&root).unwrap(), vec![grant]);
        edit(&root, Vec::clear).unwrap();
        assert!(status(&root, "desk", "call").unwrap().is_none());
        std::fs::remove_file(root.join(FILE)).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
