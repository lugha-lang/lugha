//! Workspaces: a `lugha.toml` holding only `[workspace]` and its
//! `members = ["a/b", …]` gives the packages it lists one `lugha.lock`,
//! beside it, and one version of each git package. A build finds its
//! workspace by walking up from its own manifest's folder, within the
//! same bounds as the manifest lookup, and belongs to it only if listed.

use std::path::{Path, PathBuf};

use super::fetch::Wanted;
use super::layout::LoadEnv;
use super::link_table::strings;
use super::lock::LOCK;
use super::manifest::{self, MANIFEST, strip_comment};
use super::packages::Packages;
use super::paths::{exists, normalized};
use super::{LoadError, Loaded, ManifestFile, Read};
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// The table that makes a manifest a workspace's.
const HEADER: &str = "[workspace]";

/// A workspace manifest found above a build's own: its folder and text.
pub(super) struct Found {
    pub folder: PathBuf,
    pub text: String,
}

/// One folder `members` lists, as written, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Member {
    pub path: String,
    pub span: Span,
}

/// True if `text` is a workspace's manifest: it has the `[workspace]` table.
pub(super) fn is_workspace(text: &str) -> bool {
    text.lines().any(|l| strip_comment(l).trim() == HEADER)
}

/// True if the manifest at `file` is a workspace's: it governs no
/// program, so the manifest lookup passes over it.
pub(super) fn is_workspace_file(read: &mut Read<'_>, file: &Path) -> bool {
    // An unreadable manifest is no workspace; the build that reads it says why.
    read(file).is_ok_and(|bytes| is_workspace(&String::from_utf8_lossy(&bytes)))
}

/// The workspace above the build whose manifest is in `manifest_folder`,
/// if it has one: the walk starts at the folder's parent and stops, as the
/// manifest lookup does, past a folder holding `.git`, at `home`, or at
/// the top, so a workspace above a repository is never used. `None` when
/// the build has no manifest of its own.
pub(super) fn find(manifest_folder: &Path, read: &mut Read<'_>, env: &LoadEnv) -> Option<Found> {
    if !exists(read, &manifest_folder.join(MANIFEST)) {
        return None;
    }
    let mut dir = manifest_folder.to_path_buf();
    loop {
        let absolute = normalized(&env.cwd.join(&dir));
        let boundary = exists(read, &dir.join(".git")) || env.home.as_deref() == Some(&absolute);
        if boundary || absolute.parent().is_none() {
            return None;
        }
        dir = normalized(&dir.join(".."));
        // A manifest that can't be read is passed over as a plain one: the
        // walk only looks for a workspace.
        if let Ok(bytes) = read(&dir.join(MANIFEST)) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if is_workspace(&text) {
                return Some(Found { folder: dir, text });
            }
        }
    }
}

/// The members of the workspace manifest `text`, which starts at offset
/// `base`, and an E0321 for every line that isn't blank, a comment, the
/// `[workspace]` header or one `members` list of folders below it.
pub(super) fn parse(text: &str, base: usize) -> (Vec<Member>, Vec<Diagnostic>) {
    let (mut members, mut errors) = (Vec::new(), Vec::new());
    let (mut header, mut listed) = (None::<Span>, false);
    let mut start = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let span = Span::new(base + start, base + start + line.len());
        start += raw.len();
        let code = strip_comment(line).trim();
        if code.is_empty() {
            continue;
        }
        if code == HEADER {
            match header {
                Some(_) => errors.push(malformed(format!("`{HEADER}` appears twice"), span)),
                None => header = Some(span),
            }
            continue;
        }
        let value = code
            .split_once('=')
            .filter(|(key, _)| key.trim() == "members")
            .map(|(_, value)| value.trim());
        let members_line = value.is_some() && header.is_some() && !code.starts_with('[');
        let why = match value {
            _ if code.starts_with('[') => Err(format!(
                "a workspace's `lugha.toml` holds only `{HEADER}`, not `{code}`: \
                 put the package in a member's folder"
            )),
            _ if header.is_none() => Err("`members` needs the `[workspace]` table first".into()),
            None => Err(format!(
                "`{code}` is not a workspace key: it holds only `members`"
            )),
            Some(_) if listed => Err("`members` appears twice".into()),
            Some(value) => strings(value, "members"),
        };
        match why {
            Ok(paths) => {
                listed = true;
                let mut from = 0;
                for path in paths {
                    let at = located(line, &path, span, &mut from);
                    if let Err(why) = check_member(&path) {
                        errors.push(malformed(why, at));
                    } else if members.iter().any(|m: &Member| m.path == path) {
                        errors.push(malformed(format!("`{path}` is listed twice"), at));
                    } else {
                        members.push(Member { path, span: at });
                    }
                }
            }
            Err(why) => errors.push(malformed(why, span)),
        }
        listed |= members_line;
    }
    if let (Some(at), false) = (header, listed) {
        errors.push(malformed("the workspace lists no `members`".into(), at));
    }
    (members, errors)
}

/// Where `"path"` is in `line`, whose span is `span`, at or after
/// `*from`, which moves past it; the whole line when it can't be found.
fn located(line: &str, path: &str, span: Span, from: &mut usize) -> Span {
    let quoted = format!("\"{path}\"");
    match line.get(*from..).and_then(|rest| rest.find(&quoted)) {
        Some(i) => {
            let start = *from + i;
            *from = start + quoted.len();
            Span::new(span.start + start, span.start + *from)
        }
        None => span,
    }
}

/// Whether `path` names a folder below the workspace: relative, `/`
/// between parts, none empty, `.` or `..`.
fn check_member(path: &str) -> Result<(), String> {
    let plain = !path.is_empty()
        && !path.contains('\\')
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..");
    match plain {
        true => Ok(()),
        false => Err(format!(
            "`{path}` is not a member folder: write a folder below the workspace, \
             such as `packages/core`"
        )),
    }
}

/// E0321 for a workspace manifest's line.
fn malformed(why: String, span: Span) -> Diagnostic {
    Diagnostic::error("E0321", format!("bad `{MANIFEST}` line: {why}"), span).with_help(
        "a workspace's `lugha.toml` holds `[workspace]` and \
         `members = [\"packages/core\", \"packages/shell\"]`, nothing else",
    )
}

impl Packages {
    /// Reads the build's lock: the workspace's, beside its manifest, when
    /// the build's package is one of its members; else beside the build's
    /// own manifest, or once from beside the main file, an older build's.
    /// Returns the folder the lock belongs in.
    pub(super) fn read_lock(
        &mut self,
        read: &mut Read<'_>,
        base: &mut usize,
        loaded: &mut Loaded,
    ) -> Result<PathBuf, LoadError> {
        let (own, root) = (self.manifest_folder.clone(), self.root.clone());
        if let Some(folder) = self.join_workspace(read, base, loaded)? {
            self.fetcher.workspace = true;
            self.fetcher.read_lock(&folder, read, base, loaded)?;
            if exists(read, &own.join(LOCK)) {
                let at = self.member_at.expect("a member has its line");
                loaded.diagnostics.push(stale_lock(&own, &folder, at));
            }
            return Ok(folder);
        }
        if !self.fetcher.read_lock(&own, read, base, loaded)?
            && normalized(&root) != normalized(&own)
        {
            self.fetcher.moved = self.fetcher.read_lock(&root, read, base, loaded)?;
        }
        Ok(own)
    }

    /// The workspace's folder when the build belongs to the one found
    /// above it: its manifest joins the offset space at `*base`, its
    /// errors are reported, and the other members' requirements on git
    /// packages go to the fetcher.
    fn join_workspace(
        &mut self,
        read: &mut Read<'_>,
        base: &mut usize,
        loaded: &mut Loaded,
    ) -> Result<Option<PathBuf>, LoadError> {
        let Some(found) = self.workspace.take() else {
            return Ok(None);
        };
        let (members, errors) = parse(&found.text, *base);
        let own = normalized(&self.cwd.join(&self.manifest_folder));
        let place = |m: &Member| found.folder.join(&m.path);
        let Some(me) = members
            .iter()
            .find(|m| normalized(&self.cwd.join(place(m))) == own)
        else {
            return Ok(None);
        };
        self.member_at = Some(me.span);
        loaded.diagnostics.extend(errors);
        let file = found.folder.join(MANIFEST);
        let start = *base;
        *base = start
            .checked_add(found.text.len() + 1)
            .ok_or(LoadError::TooLarge)?;
        for member in &members {
            match member_manifest(read, &place(member), member) {
                Err(d) => loaded.diagnostics.push(*d),
                Ok(_) if member == me => {}
                Ok(text) => self.fetcher.wanted.extend(wanted(&text, &member.path)),
            }
        }
        loaded.manifests.push(ManifestFile {
            file,
            base: start,
            text: found.text,
        });
        Ok(Some(found.folder))
    }
}

/// Member `m`'s manifest text, in `folder`, or the diagnostic for its
/// line: E0322 when its folder or manifest is missing, E0321 when it is a
/// workspace too.
fn member_manifest(
    read: &mut Read<'_>,
    folder: &Path,
    m: &Member,
) -> Result<String, Box<Diagnostic>> {
    let file = folder.join(MANIFEST);
    let what = match (exists(read, folder), exists(read, &file)) {
        (false, _) => "doesn't exist",
        (true, false) => "has no `lugha.toml`",
        (true, true) => "",
    };
    if !what.is_empty() {
        let message = format!("workspace member `{}` {what}", m.path);
        let d = Diagnostic::error("E0322", message, m.span)
            .with_help("a member is a package's folder, holding its `lugha.toml`");
        return Err(Box::new(d));
    }
    // A member whose manifest can't be read is reported by its own builds.
    let text = read(&file)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if is_workspace(&text) {
        let why = format!("`{}` is a workspace itself: workspaces don't nest", m.path);
        return Err(Box::new(malformed(why, m.span)));
    }
    Ok(text)
}

/// The git entries of member `member`'s manifest `text`, as requirements
/// a fresh resolve must meet. Its own errors are reported by its builds.
fn wanted(text: &str, member: &str) -> Vec<Wanted> {
    let (manifest, _) = manifest::parse(text, 0);
    manifest
        .entries
        .into_iter()
        .filter_map(|e| {
            Some(Wanted {
                url: e.git?,
                requirement: e.requirement?,
                name: e.name,
                folder: e.folder,
                member: member.to_string(),
            })
        })
        .collect()
}

/// W0111 at the member's line: the member's own `lugha.lock` is no
/// longer read.
fn stale_lock(member: &Path, workspace: &Path, at: Span) -> Diagnostic {
    Diagnostic::warning(
        "W0111",
        format!(
            "`{}` is not read: this package is a workspace member",
            member.join(LOCK).display()
        ),
        at,
    )
    .with_help(format!(
        "its builds use `{}`; delete the member's own lock",
        workspace.join(LOCK).display()
    ))
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
