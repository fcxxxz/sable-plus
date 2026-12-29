//! Session-scoped security operations. All encryption, device authentication,
//! secret storage and backup handling stay in sable-core.
use crate::client::failure;
use anyhow::{Context, Result, ensure};
use sable_core::{
    Core,
    api::encryption::*,
    protocol::{
        DeviceView, EncryptionStatusView, KeyBackupDownloadView, KeyBackupStatusView,
        RecoveryStateView, RpcCode, SignOutSafetyView, VerificationStateView,
    },
};
use std::sync::Arc;

pub struct Overview {
    pub encryption: EncryptionStatusView,
    pub backup: Result<KeyBackupStatusView, String>,
    pub devices: Vec<DeviceView>,
}

pub enum Request {
    Overview,
    StartVerification(String),
    Verify {
        flow: String,
        revision: u64,
        action: crate::verification::Action,
    },
    CheckLogout,
    Rename {
        device: String,
        name: String,
    },
    Revoke {
        devices: Vec<String>,
        password: Option<String>,
    },
    Enable,
    Recover(String),
    Download,
    Export {
        room: Option<String>,
        file: std::path::PathBuf,
        passphrase: String,
    },
    Import {
        file: std::path::PathBuf,
        passphrase: String,
    },
}

pub enum Response {
    VerificationStarted(String),
    VerificationSent,
    Overview(Box<Overview>),
    LogoutRisk(Option<&'static str>),
    Renamed,
    Revoke {
        remaining: Vec<String>,
        challenge: bool,
        account_page: Option<String>,
        error: Option<String>,
    },
    RecoveryKey(String),
    Recovered,
    Download(KeyBackupDownloadView),
    Exported,
    Imported {
        imported: u64,
        total: u64,
    },
}

pub type Reply = tokio::sync::oneshot::Sender<Result<Response, String>>;

fn risk(s: SignOutSafetyView) -> Option<&'static str> {
    if !s.has_encrypted_rooms {
        None
    } else if !matches!(s.encryption.verification, VerificationStateView::Verified) {
        Some("这台设备尚未验证，退出后可能无法恢复加密消息。")
    } else if !matches!(s.encryption.recovery, RecoveryStateView::Enabled) {
        Some("尚未配置可用的恢复密钥。请先设置恢复方式。")
    } else if !s.backup_enabled {
        Some("密钥备份未启用。退出后可能丢失加密历史。")
    } else if !s.backup_uploaded {
        Some("部分密钥还没有备份。建议备份完成后再退出。")
    } else {
        None
    }
}

async fn devices(core: &Arc<Core>) -> Result<Vec<DeviceView>> {
    let rows = core.run(DevicesParams {}).await.map_err(failure)?.devices;
    ensure!(
        rows.iter().any(|row| row.is_own),
        "暂时无法确认当前设备，请刷新"
    );
    Ok(rows)
}

fn security_error(error: sable_core::protocol::RpcError) -> anyhow::Error {
    match error.code {
        RpcCode::BackupExists => anyhow::anyhow!("此账号已经有备份，请使用已有恢复密钥解锁。"),
        RpcCode::BackupPaused => anyhow::anyhow!("此账号已暂停备份。"),
        RpcCode::KeyStorageOutOfSync => {
            anyhow::anyhow!("密钥存储与当前身份不一致，请在已验证的设备上检查。")
        }
        RpcCode::Denied => anyhow::anyhow!("无法解锁，请检查恢复密钥或口令。"),
        _ => failure(error),
    }
}

pub async fn execute(core: &Arc<Core>, action: Request) -> Result<Response> {
    match action {
        Request::StartVerification(device) => crate::verification::start(core, device)
            .await
            .map(Response::VerificationStarted),
        Request::Verify { flow, action, .. } => {
            crate::verification::answer(core, flow, action).await?;
            Ok(Response::VerificationSent)
        }
        Request::CheckLogout => {
            let status = core.run(SignOutSafetyParams {}).await.map_err(failure)?;
            Ok(Response::LogoutRisk(risk(status)))
        }
        Request::Overview => {
            let (status, backup, devices) = tokio::join!(
                core.run(StatusParams {}),
                core.run(KeyBackupStatusParams {}),
                core.run(DevicesParams {})
            );
            Ok(Response::Overview(Box::new(Overview {
                encryption: status.map_err(failure)?,
                backup: backup.map_err(|e| failure(e).to_string()),
                devices: devices.map_err(failure)?.devices,
            })))
        }
        Request::Rename { device, name } => {
            let name = name.trim();
            ensure!(
                !name.is_empty() && name.len() <= 255 && !name.chars().any(char::is_control),
                "请输入有效的设备名"
            );
            let row = devices(core)
                .await?
                .into_iter()
                .find(|d| d.device_id.as_str() == device)
                .context("设备已离线或移除，请刷新")?;
            core.run(RenameDeviceParams {
                device_id: row.device_id,
                display_name: name.into(),
            })
            .await
            .map_err(failure)?;
            Ok(Response::Renamed)
        }
        Request::Revoke {
            devices: ids,
            password,
        } => {
            let saved = devices(core).await?;
            ensure!(
                !ids.is_empty()
                    && ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len(),
                "请重新选择设备"
            );
            ensure!(
                ids.iter().all(|id| saved
                    .iter()
                    .any(|row| row.device_id.as_str() == id && !row.is_own)),
                "只能移除已登录的其他设备，请刷新"
            );
            for (i, id) in ids.iter().enumerate() {
                let result = core
                    .run(DeleteDeviceParams {
                        device_id: id.as_str().into(),
                        password: password.clone(),
                    })
                    .await;
                let (challenge, account_page, error) = match result {
                    Ok(None) => continue,
                    Ok(Some(uri)) => (false, Some(uri), None),
                    Err(e) => match e.code {
                        RpcCode::InteractiveAuthRequired { stages }
                            if stages.iter().any(|s| s == "m.login.password") =>
                        {
                            (true, None, None)
                        }
                        RpcCode::Denied if password.is_some() => {
                            (true, None, Some("验证失败，请检查密码".into()))
                        }
                        _ => (false, None, Some(failure(e).to_string())),
                    },
                };
                return Ok(Response::Revoke {
                    remaining: ids[i..].to_vec(),
                    challenge,
                    account_page,
                    error,
                });
            }
            Ok(Response::Revoke {
                remaining: vec![],
                challenge: false,
                account_page: None,
                error: None,
            })
        }
        Request::Enable => {
            let key = core
                .run(EnableRecoveryParams {
                    passphrase: None,
                    replace_backup: false,
                    resume_backup: false,
                })
                .await
                .map_err(security_error)?;
            Ok(Response::RecoveryKey(key))
        }
        Request::Recover(key) => {
            ensure!(!key.trim().is_empty(), "请输入恢复密钥或口令");
            core.run(RecoverIdentityParams { recovery_key: key })
                .await
                .map_err(security_error)?;
            Ok(Response::Recovered)
        }
        Request::Export {
            room,
            file,
            passphrase,
        } => {
            ensure!(!passphrase.is_empty(), "请输入导出口令");
            let room_id = room
                .map(sable_core::ruma::RoomId::parse)
                .transpose()
                .context("房间地址无效")?;
            let text = core
                .run(ExportRoomKeysParams {
                    room_id,
                    passphrase,
                })
                .await
                .map_err(failure)?;
            tokio::task::spawn_blocking(move || write_key_file(&file, &text)).await??;
            Ok(Response::Exported)
        }
        Request::Import { file, passphrase } => {
            ensure!(!passphrase.is_empty(), "请输入密钥文件口令");
            let export = tokio::task::spawn_blocking(move || read_key_file(&file)).await??;
            let result = core
                .run(ImportRoomKeysParams { export, passphrase })
                .await
                .map_err(|error| match error.code {
                    RpcCode::InvalidKeyExport | RpcCode::Denied => {
                        anyhow::anyhow!("口令错误或密钥文件无效，请重新输入")
                    }
                    _ => failure(error),
                })?;
            Ok(Response::Imported {
                imported: result.imported,
                total: result.total,
            })
        }
        Request::Download => {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let report = core
                .run(DownloadKeyBackupParams {
                    request_id: format!("native-{id}"),
                })
                .await
                .map_err(failure)?;
            Ok(Response::Download(report))
        }
    }
}

fn read_key_file(path: &std::path::Path) -> Result<String> {
    use std::io::Read;
    const MAX_BYTES: u64 = 256 * 1024 * 1024;
    ensure!(path.is_file(), "请选择密钥文件");
    let file = std::fs::File::open(path).context("无法读取密钥文件")?;
    ensure!(file.metadata()?.len() <= MAX_BYTES, "密钥文件超过 256 MiB");
    let mut body = String::new();
    file.take(MAX_BYTES + 1)
        .read_to_string(&mut body)
        .context("无法读取密钥文件内容")?;
    ensure!(
        !body.is_empty() && body.len() as u64 <= MAX_BYTES,
        "密钥文件无效或过大"
    );
    Ok(body)
}

fn write_key_file(path: &std::path::Path, export: &str) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().context("保存目录无效")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).context("无法在这里保存密钥文件")?;
    tmp.write_all(export.as_bytes())
        .context("写入密钥文件失败")?;
    tmp.as_file().sync_all().context("保存密钥文件失败")?;
    tmp.persist_noclobber(path)
        .context("无法保存密钥，请检查目录权限并选择未占用的文件名")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn export_never_overwrites_existing_data() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("keys.txt");
        super::write_key_file(&file, "old").unwrap();
        assert!(super::write_key_file(&file, "new").is_err());
        assert_eq!(super::read_key_file(&file).unwrap(), "old");
        assert!(super::read_key_file(dir.path()).is_err());
    }
}
