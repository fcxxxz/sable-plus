use gpui::{App, PathPromptOptions, Task};
use std::path::{Path, PathBuf};

/// GPUI's in-memory TestPlatform implements simulate_new_path_selection but
/// not prompt_for_paths. Both cases return an explicitly selected single file.
pub(super) fn choose(cx: &mut App, title: &'static str) -> Task<Option<Option<PathBuf>>> {
    if cfg!(test) {
        let chosen = cx.prompt_for_new_path(Path::new("."), None);
        return cx.spawn(async move |_| chosen.await.ok().and_then(Result::ok));
    }
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(title.into()),
    });
    cx.spawn(async move |_| {
        chosen
            .await
            .ok()
            .and_then(Result::ok)
            .map(|files| files.and_then(|mut files| files.pop()))
    })
}
