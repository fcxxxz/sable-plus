//! Matrix device verification is owned by the shared SDK. The native shell
//! presents the SDK's comparison and transports QR pixels without logging them.
use crate::client::failure;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sable_core::{
    Core,
    api::encryption::*,
    protocol::{QrCodeView, VerificationView},
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

pub enum Action {
    Accept,
    StartComparison,
    Confirm,
    Mismatch,
    Scan(PathBuf),
    Cancel,
}

impl Action {
    pub fn allowed(&self, state: &VerificationView) -> bool {
        use VerificationView::*;
        match self {
            Self::Accept => matches!(
                state,
                Requested {
                    is_self: true,
                    initiated_by_us: false
                }
            ),
            Self::StartComparison => matches!(
                state,
                Choose {
                    can_compare: true,
                    ..
                }
            ),
            Self::Scan(_) => matches!(state, Choose { can_scan: true, .. }),
            Self::Confirm => matches!(state, Compare { .. } | Scanned),
            Self::Mismatch => matches!(state, Compare { .. }),
            Self::Cancel => !matches!(state, Done | Cancelled { .. }),
        }
    }
}

pub async fn start(core: &Arc<Core>, device: String) -> Result<String> {
    let user_id = core.user_id().context("请重新登录")?;
    let devices = core.run(DevicesParams {}).await.map_err(failure)?.devices;
    let target = devices
        .into_iter()
        .find(|d| d.device_id.as_str() == device && !d.is_own && d.has_keys)
        .context("无法验证这台设备，请刷新")?;
    core.run(RequestVerificationParams {
        user_id,
        device_id: Some(target.device_id),
    })
    .await
    .map_err(failure)
}

pub async fn answer(core: &Arc<Core>, flow_id: String, action: Action) -> Result<()> {
    let user_id = core.user_id().context("请重新登录")?;
    let result = match action {
        Action::Accept => {
            core.run(AcceptVerificationParams { user_id, flow_id })
                .await
        }
        Action::StartComparison => {
            core.run(StartSasVerificationParams { user_id, flow_id })
                .await
        }
        Action::Confirm => {
            core.run(ConfirmVerificationParams { user_id, flow_id })
                .await
        }
        Action::Cancel | Action::Mismatch => {
            core.run(CancelVerificationParams {
                user_id,
                flow_id,
                mismatch: matches!(action, Action::Mismatch),
            })
            .await
        }
        Action::Scan(file) => {
            let data = tokio::task::spawn_blocking(move || decode(&file))
                .await
                .context("无法读取二维码")??;
            core.run(ScanVerificationQrParams {
                user_id,
                flow_id,
                data,
            })
            .await
        }
    };
    result.map_err(|e| match e.code {
        sable_core::protocol::RpcCode::InvalidVerificationCode => {
            anyhow::anyhow!("二维码不属于这次验证，请重新选择")
        }
        sable_core::protocol::RpcCode::UnknownVerification => {
            anyhow::anyhow!("验证已失效，请重新发起")
        }
        _ => failure(e),
    })
}

pub fn valid_code(qr: &QrCodeView) -> bool {
    (21..=177).contains(&qr.width)
        && qr.width % 4 == 1
        && qr.modules.len() == (qr.width * qr.width) as usize
        && qr.modules.bytes().all(|p| matches!(p, b'0' | b'1'))
}

fn decode(file: &Path) -> Result<String> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    ensure!(file.is_file(), "请选择二维码图片");
    std::fs::File::open(file)
        .context("无法打开图片")?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "图片超过 16 MiB");
    let format = image::guess_format(&bytes).context("请使用 PNG 或 JPEG 图片")?;
    ensure!(
        matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg),
        "请使用 PNG 或 JPEG 图片"
    );
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().context("图片无效或尺寸过大")?.into_luma8();
    let mut scanner = quircs::Quirc::default();
    let mut codes = scanner
        .identify(img.width() as usize, img.height() as usize, img.as_raw())
        .filter_map(|code| code.ok()?.decode().ok())
        .filter(|v| v.payload.starts_with(b"MATRIX"));
    let code = codes.next().context("未找到 Matrix 验证二维码")?;
    ensure!(codes.next().is_none(), "请选择只包含一个验证二维码的图片");
    Ok(STANDARD.encode(code.payload))
}

#[cfg(test)]
mod tests {
    use super::{Action, QrCodeView, VerificationView::*, valid_code};

    #[test]
    fn comparison_needs_the_user_and_never_accepts_an_unrelated_phase() {
        let comparison = Compare {
            emojis: vec![],
            decimals: (1111, 2222, 3333),
        };
        assert!(Action::Confirm.allowed(&comparison) && Action::Mismatch.allowed(&comparison));
        assert!(Action::Accept.allowed(&Requested {
            is_self: true,
            initiated_by_us: false
        }));
        assert!(!Action::Accept.allowed(&Requested {
            is_self: true,
            initiated_by_us: true
        }));
        for state in [
            Waiting,
            Confirmed,
            Reciprocated,
            Done,
            Cancelled {
                reason: String::new(),
            },
        ] {
            assert!(!Action::Confirm.allowed(&state));
        }
        for width in [0, 22, 181, u32::MAX] {
            assert!(!valid_code(&QrCodeView {
                width,
                modules: "1".into()
            }));
        }
    }
}
