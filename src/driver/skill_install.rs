//! `lughac skill --install`: the whole skill written where Claude Code
//! reads skills, `<home>/.claude/skills/lugha/` or, for one project,
//! `./.claude/skills/lugha/`. Only an older copy of the Lugha skill is
//! ever replaced there; anything else at that path is left alone.

use std::fs;
use std::path::{Path, PathBuf};

use crate::skill::{NAME, PAGES, field};

/// The variable naming the user's home folder on this system.
const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// What an install did: the folder written, the version it holds, and the
/// version of the copy it replaced, if it replaced one.
pub(super) struct Installed {
    pub(super) folder: PathBuf,
    pub(super) version: &'static str,
    pub(super) replaced: Option<String>,
}

/// The version a skill's overview names (`lughac:` in its front matter),
/// or `"unknown"` for a copy written before it named one.
fn version_of(overview: &str) -> &str {
    field(overview, "lughac").map_or("unknown", |v| v.trim_matches('"'))
}

/// The folder skills go in: under the home folder, or with `project`
/// under the current folder.
fn skills_folder(project: bool) -> Result<PathBuf, String> {
    let base = if project {
        std::env::current_dir().map_err(|e| format!("can't read the current folder: {e}"))?
    } else {
        // The home folder comes from the environment: it must be a full
        // path, so a stray relative value can't place files elsewhere.
        let home = std::env::var_os(HOME)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| format!("no home folder: `{HOME}` isn't set"))?;
        let home = PathBuf::from(home);
        if !home.is_absolute() {
            return Err(format!("`{HOME}` is `{}`, not a full path", home.display()));
        }
        home
    };
    Ok(base.join(".claude").join("skills"))
}

/// Whether `folder` is a real folder (not a link) holding a Lugha skill:
/// its `SKILL.md` says `name: lugha`. Gives that copy's version.
fn our_copy(folder: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(folder).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let overview = fs::read_to_string(folder.join("SKILL.md")).ok()?;
    (field(&overview, "name") == Some(NAME)).then(|| version_of(&overview).to_string())
}

/// Removes `folder`, a copy of the skill this command wrote.
fn remove(folder: &Path) -> Result<(), String> {
    // `remove_dir_all` removes a link inside as the link itself, never
    // following it out of the folder.
    fs::remove_dir_all(folder).map_err(|e| format!("can't remove {}: {e}", folder.display()))
}

/// Clears a leftover from an install that stopped halfway, if it is ours.
fn clear_leftover(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    match our_copy(path) {
        Some(_) => remove(path),
        None => Err(format!(
            "{} holds something that isn't the Lugha skill; move it away first",
            path.display()
        )),
    }
}

/// Writes every page into `folder`, which doesn't exist yet.
fn write_pages(folder: &Path) -> Result<(), String> {
    // The overview first: a copy cut short still names itself, so a later
    // install recognises it as ours and clears it.
    for (path, page) in PAGES {
        // Paths are the embedded pages' own, relative and without `..`.
        let file = folder.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("can't create {}: {e}", parent.display()))?;
        }
        fs::write(&file, page).map_err(|e| format!("can't write {}: {e}", file.display()))?;
    }
    Ok(())
}

/// Installs the skill; what was written, or why not. The new copy is
/// written beside the old one and swapped in by renaming, so a failure
/// leaves a whole copy in place, the old or the new.
pub(super) fn install(project: bool) -> Result<Installed, String> {
    let skills = skills_folder(project)?;
    let folder = skills.join(NAME);
    let fresh = skills.join(format!("{NAME}.new"));
    let old = skills.join(format!("{NAME}.old"));
    let replaced = match fs::symlink_metadata(&folder) {
        Err(_) => None,
        Ok(_) => Some(our_copy(&folder).ok_or_else(|| {
            format!(
                "{} holds something that isn't the Lugha skill; move it away first",
                folder.display()
            )
        })?),
    };
    clear_leftover(&fresh)?;
    clear_leftover(&old)?;
    fs::create_dir_all(&skills).map_err(|e| format!("can't create {}: {e}", skills.display()))?;
    write_pages(&fresh)?;
    if replaced.is_some() {
        fs::rename(&folder, &old).map_err(|e| format!("can't move {}: {e}", folder.display()))?;
    }
    fs::rename(&fresh, &folder).map_err(|e| format!("can't move {}: {e}", fresh.display()))?;
    if replaced.is_some() {
        remove(&old)?;
    }
    Ok(Installed {
        folder,
        version: version_of(PAGES[0].1),
        replaced,
    })
}
