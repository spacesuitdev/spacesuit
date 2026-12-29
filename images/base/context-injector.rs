//! Retire verified workspace injection on retained volumes. New projects
//! publish their complete guide through the ordinary Codex home file path.
use std::{
    collections::BTreeSet,
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MAX_FILES: usize = 64;
const MAX_AGENTS_BYTES: usize = 4 * 1024 * 1024;
const STATE_NAME: &str = "spacesuit-context.state";
const LOCK_NAME: &str = "spacesuit-context.lock";

struct StateFile {
    target: String,
    content_hash: String,
}

struct State {
    nonce: String,
    agents_existed: bool,
    agents_tracked: bool,
    agents_skip_before: bool,
    agents_mode: u32,
    authored_hash: String,
    files: Vec<StateFile>,
}

struct LockGuard {
    path: PathBuf,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.path.join("owner"));
        let _ = fs::remove_dir(&self.path);
    }
}

fn main() {
    if run().is_err() {
        eprintln!("spacesuit workspace context cleanup failed");
        std::process::exit(74);
    }
}

fn run() -> io::Result<()> {
    let workspace = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(invalid)?;
    let workspace = fs::canonicalize(workspace)?;
    require_directory(&workspace)?;
    // Match the empty request understood by retained base images.
    let mut input = Vec::new();
    io::stdin().take(13).read_to_end(&mut input)?;
    if input != b"SPCTX01\0\0\0\0\0" {
        return Err(invalid());
    }
    let info = workspace.join(".git/info");
    let state_path = info.join(STATE_NAME);
    if !state_path.try_exists().or_else(|error| {
        // A linked worktree uses a .git file and cannot hold this state.
        if error.kind() == io::ErrorKind::NotADirectory {
            Ok(false)
        } else {
            Err(error)
        }
    })? {
        return Ok(());
    }
    require_directory(&workspace.join(".git"))?;
    require_directory(&info)?;
    discover_git_dir(&workspace)?;
    let _lock = acquire_lock(&info)?;
    let state_bytes = read_bounded_or_empty(&state_path, 64 * 1024)?;
    let state = parse_state(std::str::from_utf8(&state_bytes).map_err(|_| invalid())?)?;
    validate_old_targets(&workspace, &state)?;

    // Only remove the exact block. Keep authored edits following our prefix,
    // including a draft added when there was no repository guide.
    let exclude_path = info.join("exclude");
    let exclude = read_bounded_or_empty(&exclude_path, 1024 * 1024)?;
    let block = exclude_block(&state);
    let start = find_once(&exclude, &block)?;
    let mut restored = exclude;
    restored.drain(start..start + block.len());

    let agents = workspace.join("AGENTS.md");
    let current = read_bounded_or_empty(&agents, MAX_AGENTS_BYTES)?;
    let prefix = reference_prefix(&state.files);
    let tracked = git_path_is_tracked(&workspace, "AGENTS.md")?;
    let authored = current.strip_prefix(prefix.as_slice());
    if authored.is_none() {
        // A merge may have installed the newly tracked guide over the
        // ignored view. Only accept that replacement when it matches Git.
        let hash = git_hash_bytes(&workspace, &current)?;
        if hash != state.authored_hash
            && (!tracked
                || hash != parse_git_hash(&git(&workspace, &["rev-parse", ":AGENTS.md"], None)?)?)
        {
            return Err(invalid());
        }
    }
    // Restore the index first. A busy index must leave the prefix intact
    // so we can still recognize and preserve edits when cleanup retries.
    if tracked && state.agents_tracked && !state.agents_skip_before {
        git(
            &workspace,
            &["update-index", "--no-skip-worktree", "--", "AGENTS.md"],
            None,
        )?;
    }
    if let Some(authored) = authored {
        if !tracked && !state.agents_existed && authored.is_empty() {
            fs::remove_file(&agents)?;
        } else {
            write_atomic(&agents, authored, state.agents_mode, &state.nonce)?;
        }
    }
    write_atomic(&exclude_path, &restored, 0o600, &state.nonce)?;
    for file in &state.files {
        remove_owned_target(&workspace, file)?;
    }
    fs::remove_file(state_path)
}

fn discover_git_dir(workspace: &Path) -> io::Result<()> {
    let output = git(workspace, &["rev-parse", "--absolute-git-dir"], None)?;
    let text = std::str::from_utf8(&output).map_err(|_| invalid())?.trim();
    let discovered = fs::canonicalize(text)?;
    let expected = fs::canonicalize(workspace.join(".git"))?;
    if discovered != expected {
        return Err(invalid());
    }
    require_directory(&discovered)
}

fn acquire_lock(info: &Path) -> io::Result<LockGuard> {
    let path = info.join(LOCK_NAME);
    for _ in 0..2 {
        match fs::create_dir(&path) {
            Ok(()) => {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
                fs::write(path.join("owner"), std::process::id().to_string())?;
                return Ok(LockGuard { path });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let owner_path = path.join("owner");
                let owner = fs::read_to_string(&owner_path)?;
                let pid = owner.trim().parse::<u32>().map_err(|_| invalid())?;
                if Path::new("/proc").join(pid.to_string()).exists() {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "busy"));
                }
                fs::remove_file(owner_path)?;
                fs::remove_dir(&path)?;
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(io::ErrorKind::WouldBlock, "busy"))
}

fn parse_state(text: &str) -> io::Result<State> {
    let mut lines = text.lines();
    if lines.next() != Some("version\t1") {
        return Err(invalid());
    }
    let nonce = field(lines.next(), "nonce")?;
    if !valid_hex(&nonce, 32) {
        return Err(invalid());
    }
    let agents = lines.next().ok_or_else(invalid)?;
    let fields = agents.split('\t').collect::<Vec<_>>();
    if fields.len() != 7 || fields[0] != "agents" {
        return Err(invalid());
    }
    let agents_existed = parse_bool(fields[1])?;
    let agents_tracked = parse_bool(fields[2])?;
    let agents_skip_before = parse_bool(fields[3])?;
    let agents_mode = u32::from_str_radix(fields[4], 8).map_err(|_| invalid())?;
    if agents_mode > 0o777 || !valid_git_hash(fields[5]) || fields[6] != "reserved" {
        return Err(invalid());
    }
    let authored_hash = fields[5].to_owned();
    let mut files = Vec::new();
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 6 || fields[0] != "file" {
            return Err(invalid());
        }
        let order = fields[1].parse::<usize>().map_err(|_| invalid())?;
        if order != files.len()
            || !valid_hex(fields[2], 64)
            || !managed_name(fields[3])
            || !valid_git_hash(fields[4])
            || fields[5] != "owned"
        {
            return Err(invalid());
        }
        files.push(StateFile {
            target: fields[3].to_owned(),
            content_hash: fields[4].to_owned(),
        });
    }
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(invalid());
    }
    Ok(State {
        nonce,
        agents_existed,
        agents_tracked,
        agents_skip_before,
        agents_mode,
        authored_hash,
        files,
    })
}

fn validate_old_targets(workspace: &Path, state: &State) -> io::Result<()> {
    let mut names = BTreeSet::new();
    for file in &state.files {
        if !names.insert(file.target.as_str()) {
            return Err(invalid());
        }
        let path = workspace.join(&file.target);
        require_regular(&path)?;
        if git_path_is_tracked(workspace, &file.target)?
            || git_hash_file(workspace, &file.target)? != file.content_hash
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn reference_prefix(files: &[StateFile]) -> Vec<u8> {
    let mut prefix = Vec::new();
    for file in files {
        prefix.extend_from_slice(b"@");
        prefix.extend_from_slice(file.target.as_bytes());
        prefix.push(b'\n');
    }
    prefix.push(b'\n');
    prefix
}

fn exclude_block(state: &State) -> Vec<u8> {
    let mut existing = Vec::new();
    existing.extend_from_slice(format!("# spacesuit-context:{}:begin\n", state.nonce).as_bytes());
    existing.extend_from_slice(b"/AGENTS.md\n");
    for file in &state.files {
        existing.extend_from_slice(format!("/{}\n", file.target).as_bytes());
    }
    existing.extend_from_slice(format!("# spacesuit-context:{}:end\n", state.nonce).as_bytes());
    existing
}

fn find_once(haystack: &[u8], needle: &[u8]) -> io::Result<usize> {
    let matches = haystack
        .windows(needle.len())
        .enumerate()
        .filter_map(|(index, value)| (value == needle).then_some(index))
        .collect::<Vec<_>>();
    if matches.len() == 1 {
        Ok(matches[0])
    } else {
        Err(invalid())
    }
}

fn remove_owned_target(workspace: &Path, file: &StateFile) -> io::Result<()> {
    let path = workspace.join(&file.target);
    require_regular(&path)?;
    if git_path_is_tracked(workspace, &file.target)?
        || git_hash_file(workspace, &file.target)? != file.content_hash
    {
        return Err(invalid());
    }
    fs::remove_file(path)
}

fn git_path_is_tracked(workspace: &Path, path: &str) -> io::Result<bool> {
    let status = Command::new("git")
        .current_dir(workspace)
        .args(["ls-files", "--error-unmatch", "--", path])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(invalid()),
    }
}

fn git_hash_bytes(workspace: &Path, bytes: &[u8]) -> io::Result<String> {
    let output = git(workspace, &["hash-object", "--stdin"], Some(bytes))?;
    parse_git_hash(&output)
}

fn git_hash_file(workspace: &Path, path: &str) -> io::Result<String> {
    let output = git(
        workspace,
        &["hash-object", "--no-filters", "--", path],
        None,
    )?;
    parse_git_hash(&output)
}

fn parse_git_hash(bytes: &[u8]) -> io::Result<String> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?.trim();
    if valid_git_hash(text) {
        Ok(text.to_owned())
    } else {
        Err(invalid())
    }
}

fn git(workspace: &Path, arguments: &[&str], input: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let mut child = Command::new("git")
        .current_dir(workspace)
        .args(arguments)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(input) = input {
        child.stdin.take().ok_or_else(invalid)?.write_all(input)?;
    }
    let output = child.wait_with_output()?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(invalid())
    }
}

fn write_atomic(path: &Path, bytes: &[u8], mode: u32, nonce: &str) -> io::Result<()> {
    reject_link(path)?;
    let parent = path.parent().ok_or_else(invalid)?;
    require_directory(parent)?;
    let stage = parent.join(format!(".spacesuit-write-{nonce}-{}", random_hex(8)?));
    let result = (|| {
        write_new_file(&stage, bytes, mode)?;
        fs::rename(&stage, path)?;
        Ok(())
    })();
    let _ = fs::remove_file(stage);
    result
}

fn write_new_file(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

fn read_bounded_or_empty(path: &Path, maximum: usize) -> io::Result<Vec<u8>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() || metadata.len() > maximum as u64 {
                return Err(invalid());
            }
            let mut bytes = Vec::with_capacity(metadata.len() as usize);
            File::open(path)?
                .take(maximum as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > maximum {
                Err(invalid())
            } else {
                Ok(bytes)
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn require_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn require_regular(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_file() && !metadata.file_type().is_symlink() {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn reject_link(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(invalid()),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn random_hex(bytes: usize) -> io::Result<String> {
    let mut random = vec![0_u8; bytes];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let mut text = String::with_capacity(bytes * 2);
    for byte in random {
        use std::fmt::Write as _;
        write!(&mut text, "{byte:02x}").map_err(|_| invalid())?;
    }
    Ok(text)
}

fn managed_name(value: &str) -> bool {
    // The suffix was inserted before the last extension, which may itself
    // contain a hyphen. No part of an arbitrary path may be selected.
    let stem = value.rsplit_once('.').map_or(value, |(stem, _)| stem);
    [stem, value].iter().any(|name| {
        name.rsplit_once('-')
            .is_some_and(|(base, suffix)| !base.is_empty() && valid_hex(suffix, 32))
    }) && value.len() <= 240
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn valid_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_git_hash(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn parse_bool(value: &str) -> io::Result<bool> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(invalid()),
    }
}

fn field(line: Option<&str>, name: &str) -> io::Result<String> {
    let line = line.ok_or_else(invalid)?;
    line.strip_prefix(name)
        .and_then(|value| value.strip_prefix('\t'))
        .filter(|value| !value.contains('\t'))
        .map(str::to_owned)
        .ok_or_else(invalid)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid context state")
}
