//! Offline highlighting for fenced code. The renderer keeps the original UTF-8
//! source and can change theme without parsing it a second time.
use std::{
    ops::Range,
    sync::LazyLock,
    time::{Duration, Instant},
};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paint {
    pub range: Range<usize>,
    pub light: u32,
    pub dark: u32,
}

// Match the aliases in src/lib/ui/offline-code.ts explicitly. Looking up arbitrary
// extensions can give an unknown fence an unrelated grammar.
fn extension(language: &str) -> Option<&'static str> {
    Some(match language.trim().to_ascii_lowercase().as_str() {
        "bash" | "sh" | "zsh" | "shell" => "sh",
        "c" | "h" => "c",
        "cpp" | "c++" | "cxx" | "hpp" => "cpp",
        "csharp" | "cs" | "c#" => "cs",
        "css" => "css",
        "diff" | "patch" => "diff",
        "go" | "golang" => "go",
        "java" => "java",
        "javascript" | "js" | "jsx" | "mjs" | "cjs" => "js",
        "json" | "jsonc" => "json",
        "kotlin" | "kt" => "kt",
        "markdown" | "md" => "md",
        "php" => "php",
        "python" | "py" => "py",
        "rust" | "rs" => "rs",
        "sql" => "sql",
        "swift" => "swift",
        "typescript" | "ts" | "tsx" => "ts",
        "xml" | "html" | "svg" | "markup" => "xml",
        "yaml" | "yml" => "yaml",
        _ => return None,
    })
}

// Reuse the desktop palettes from src/lib/ui/offline-code.css. Matching interned
// scope prefixes avoids allocating and splitting a name for every token.
static COLORS: LazyLock<Vec<(Scope, u32, u32)>> = LazyLock::new(|| {
    [
        ("comment markup.quote", 0x516377, 0xa0aabc),
        ("keyword storage meta.preprocessor", 0x98344e, 0xff95ad),
        ("entity.name support markup.heading", 0x6941ad, 0xc7a4ff),
        ("string markup.inserted markup.raw", 0x13684d, 0x94deb6),
        ("constant entity.other.attribute-name", 0x155fb2, 0x8acbff),
        ("variable markup.deleted", 0x97500e, 0xffc579),
    ]
    .into_iter()
    .flat_map(|(prefixes, light, dark)| {
        prefixes
            .split_whitespace()
            .filter_map(move |prefix| Scope::new(prefix).ok().map(|scope| (scope, light, dark)))
    })
    .collect()
});

fn paint_range(paints: &mut Vec<Paint>, stack: &ScopeStack, range: Range<usize>) {
    if range.is_empty() {
        return;
    }
    let Some(&(_, light, dark)) = stack.as_slice().iter().rev().find_map(|scope| {
        COLORS
            .iter()
            .find(|(prefix, _, _)| prefix.is_prefix_of(*scope))
    }) else {
        return;
    };
    if let Some(last) = paints.last_mut()
        && last.range.end == range.start
        && last.light == light
        && last.dark == dark
    {
        last.range.end = range.end;
    } else {
        paints.push(Paint { range, light, dark });
    }
}

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Empty output leaves the code block in the reader's normal foreground color.
/// Run on a worker: loading bundled grammars and matching regexes can be costly.
pub fn highlight(code: &str, language: &str) -> Vec<Paint> {
    if code.is_empty() || code.len() > 100_000 || language.len() > 64 {
        return Vec::new();
    }
    let Some(ext) = extension(language) else {
        return Vec::new();
    };
    // Syntect parses one complete line per call. Bound single calls as well as
    // total work so minified files cannot monopolize the worker.
    if code.split_inclusive('\n').any(|line| line.len() > 2_048) {
        return Vec::new();
    }
    parse(code, ext).unwrap_or_default()
}

fn parse(code: &str, ext: &str) -> Option<Vec<Paint>> {
    let syntax = SYNTAXES.find_syntax_by_extension(ext)?;
    let mut parser = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut paints = Vec::new();
    let mut offset = 0;
    let mut budget = 65_536usize;
    let start = Instant::now();
    for line in code.split_inclusive('\n') {
        let ops = parser.parse_line(line, &SYNTAXES).ok()?;
        budget = budget.checked_sub(ops.len() + 1)?;
        if start.elapsed() > Duration::from_secs(4) {
            return None;
        }
        let mut cursor = 0;
        for (index, op) in ops {
            if index < cursor || !line.is_char_boundary(index) {
                return None;
            }
            paint_range(&mut paints, &stack, offset + cursor..offset + index);
            stack.apply(&op).ok()?;
            if stack.as_slice().len() > 128 {
                return None;
            }
            cursor = index;
        }
        paint_range(&mut paints, &stack, offset + cursor..offset + line.len());
        offset += line.len();
    }
    Some(paints)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_ranges(source: &str, paints: &[Paint]) {
        assert!(!paints.is_empty(), "expected highlighting for {source:?}");
        let mut cursor = 0;
        let mut restored = String::new();
        for paint in paints {
            assert!(cursor <= paint.range.start && !paint.range.is_empty());
            assert_ne!(paint.light, paint.dark);
            assert!(paint.light <= 0xffffff && paint.dark <= 0xffffff);
            restored.push_str(&source[cursor..paint.range.start]);
            restored.push_str(&source[paint.range.clone()]);
            cursor = paint.range.end;
        }
        restored.push_str(&source[cursor..]);
        assert_eq!(restored, source);
    }

    #[test]
    fn bundled_grammars_and_fence_aliases() {
        for (aliases, code) in [
            ("bash sh zsh shell", "echo \"hello\""),
            ("c h", "int main(void) { return 0; }"),
            ("cpp c++ cxx hpp", "class Hello { public: int x; };"),
            ("csharp cs c#", "public class Hello { }"),
            ("css", "body { color: #123456; }"),
            ("diff patch", "@@ -1 +1 @@\n-old\n+new\n"),
            ("go golang", "package main\nfunc main() {}"),
            ("java", "class Hello { int x = 1; }"),
            ("javascript js jsx mjs cjs", "const x = 2;"),
            ("json jsonc", "{\"key\": true}"),
            ("kotlin kt", "fun main() { println(\"ok\") }"),
            ("markdown md", "# Heading\n"),
            ("php", "<?php echo \"hello\"; ?>"),
            ("python py", "def foo(): pass"),
            ("rust rs", "fn main() {}"),
            ("sql", "SELECT 1"),
            ("swift", "let name = \"Swift\""),
            ("typescript ts tsx", "const x: number = 2;"),
            ("xml html svg markup", "<p>Hello</p>"),
            ("yaml yml", "enabled: true\n"),
        ] {
            let mut names = aliases.split_whitespace();
            let primary = names.next().unwrap();
            let paints = highlight(code, primary);
            assert_ranges(code, &paints);
            for name in names {
                assert_eq!(highlight(code, &name.to_uppercase()), paints, "{name}");
            }
        }
    }

    #[test]
    fn byte_offsets_preserve_unicode_markup_and_multiline_context() {
        let code = "/* 第一行\r\n第二行 */\r\nconst x = \"<img src=x onerror=alert(1)>🦀\";";
        let paints = highlight(code, " JS ");
        assert_ranges(code, &paints);
        for (text, color) in [("第二行", 0x516377), ("<img", 0x13684d), ("🦀", 0x13684d)] {
            let byte = code.find(text).unwrap();
            assert!(
                paints
                    .iter()
                    .any(|p| p.range.contains(&byte) && p.light == color)
            );
        }
    }

    #[test]
    fn unsupported_or_oversized_inputs_keep_plain_text() {
        assert!(highlight("", "rs").is_empty());
        assert!(highlight("fn main() {}", "__proto__").is_empty());
        assert!(highlight(&"fn main() {}\n".repeat(8_000), "rs").is_empty());
        assert!(highlight(&"{".repeat(10_000), "js").is_empty());
    }
}
