use anyhow::{Context as _, Result, anyhow};
use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::Path;

/// Adds the Claude Code skill for the OpenCut command line tool to the project, unless the
/// project already has one. `editor_executable` is the running editor; development builds
/// have the command line tool next to it.
pub(crate) fn add_claude_skill(project_root: &Path, editor_executable: &Path) -> Result<()> {
    let directory = project_root.join(".claude/skills/opencut");
    let skill_path = directory.join("SKILL.md");
    if skill_path.try_exists()? {
        return Ok(());
    }

    let cli_name = format!("opencut{EXE_SUFFIX}");
    // 发布版的编辑器名为 OpenCut，且不附带命令行工具；在不区分大小写的磁盘上，
    // 同目录的 opencut 会指向编辑器自己。
    if editor_executable
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(&cli_name))
    {
        return Ok(());
    }
    let cli_path = editor_executable.with_file_name(&cli_name);
    if !cli_path.is_file() {
        return Err(anyhow!(
            "The OpenCut command line tool is not built: {} is missing",
            cli_path.display()
        ));
    }
    let Some(cli_path_text) = cli_path.to_str() else {
        return Err(anyhow!("{} is not valid UTF-8", cli_path.display()));
    };

    let skill =
        include_str!("../skills/opencut/SKILL.md").replace("{{OPENCUT_CLI}}", cli_path_text);
    fs::create_dir_all(&directory).context(format!("Creating {}", directory.display()))?;
    fs::write(&skill_path, skill).context(format!("Writing {}", skill_path.display()))
}
