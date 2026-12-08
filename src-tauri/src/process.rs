//! Child processes the app spawns (run_command, the Windows Recycle Bin,
//! the macOS signature read).
//!
//! Every spawn goes through [`hidden_command`]: on Windows a console child
//! (cmd, powershell) started from a GUI app opens its own console window,
//! which flashes on screen and steals focus for every command the
//! assistant runs. `CREATE_NO_WINDOW` keeps it invisible. Other platforms
//! never open a window for a child, so the helper is a plain
//! `Command::new` there.
//!
//! A source scan in the tests keeps `Command::new` out of every other
//! module, so a new spawn site cannot forget the flag.

use std::cell::Cell;
use std::ffi::OsStr;
use std::process::Command;
use std::sync::Mutex;

/// Win32 process creation flag: the child gets no console window.
/// <https://learn.microsoft.com/windows/win32/procthread/process-creation-flags>
#[cfg_attr(not(windows), allow(dead_code))]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A `std::process::Command` that never opens a console window on Windows.
pub fn hidden_command<S: AsRef<OsStr>>(program: S) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Force-end a process and every process it started.
///
/// Unix: SIGKILL the process GROUP `pid` (run_command children lead their
/// own group, `process_group(0)`). Windows: `taskkill /T /F`, which walks
/// the tree from `pid` (it must still be alive to anchor the tree).
pub fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        if let Ok(pgid) = i32::try_from(pid)
            && pgid > 0
        {
            // SAFETY: kill(2) with a negative pid signals a process group;
            // SIGKILL cannot be caught. pgid > 0, so never -0 / -1.
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = hidden_command("taskkill")
            .args(windows_tree_kill_args(pid))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// `taskkill` arguments that force-end a process and all its descendants.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_tree_kill_args(pid: u32) -> [String; 4] {
    ["/PID".into(), pid.to_string(), "/T".into(), "/F".into()]
}

// ---------------------------------------------------------------------------
// Commands running for a conversation (Stop ends them)
// ---------------------------------------------------------------------------

/// Who started a command inside a conversation: its chat turn, or one
/// subagent run (by run id). Stopping one owner leaves the others running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Turn,
    Run(i64),
}

/// Commands running right now: `(conversation_id, owner, pid)`.
static RUNNING: Mutex<Vec<(i64, Owner, u32)>> = Mutex::new(Vec::new());

thread_local! {
    /// The conversation whose tool action this thread is executing.
    static SCOPE: Cell<Option<i64>> = const { Cell::new(None) };
    /// Who that tool action belongs to (the turn unless a subagent run
    /// entered its own [`OwnerScope`]).
    static OWNER: Cell<Owner> = const { Cell::new(Owner::Turn) };
}

/// While alive, commands spawned on this thread belong to
/// `conversation_id` (so Stop can end them). Restores the previous scope.
pub struct ConversationScope(Option<i64>);

impl ConversationScope {
    pub fn enter(conversation_id: Option<i64>) -> Self {
        Self(SCOPE.with(|scope| scope.replace(conversation_id)))
    }
}

impl Drop for ConversationScope {
    fn drop(&mut self) {
        SCOPE.with(|scope| scope.set(self.0));
    }
}

/// While alive, commands spawned on this thread belong to `owner` within
/// their conversation. Restores the previous owner.
pub struct OwnerScope(Owner);

impl OwnerScope {
    pub fn enter(owner: Owner) -> Self {
        Self(OWNER.with(|current| current.replace(owner)))
    }
}

impl Drop for OwnerScope {
    fn drop(&mut self) {
        OWNER.with(|current| current.set(self.0));
    }
}

/// Registration of one running command; dropping it unregisters.
pub struct RunningCommand(Option<(i64, Owner, u32)>);

/// Register `pid` under this thread's conversation scope and owner (no
/// scope: not registered, nothing can stop it but its timeout).
pub fn register_running(pid: u32) -> RunningCommand {
    let owner = OWNER.with(Cell::get);
    let entry = SCOPE
        .with(Cell::get)
        .map(|conversation_id| (conversation_id, owner, pid));
    if let Some(entry) = entry
        && let Ok(mut running) = RUNNING.lock()
    {
        running.push(entry);
    }
    RunningCommand(entry)
}

impl Drop for RunningCommand {
    fn drop(&mut self) {
        if let Some(entry) = self.0
            && let Ok(mut running) = RUNNING.lock()
            && let Some(index) = running.iter().position(|known| *known == entry)
        {
            running.swap_remove(index);
        }
    }
}

/// The pids of the commands running for a conversation (tests observe
/// the registry through it).
#[cfg(test)]
pub fn running_for(conversation_id: i64) -> Vec<u32> {
    running_matching(|conversation, _| conversation == conversation_id)
}

/// The pids of the commands one owner runs in a conversation.
#[cfg(test)]
pub fn running_for_owner(conversation_id: i64, owner: Owner) -> Vec<u32> {
    running_matching(|conversation, who| conversation == conversation_id && who == owner)
}

#[cfg(test)]
fn running_matching(matches: impl Fn(i64, Owner) -> bool) -> Vec<u32> {
    RUNNING
        .lock()
        .map(|running| {
            running
                .iter()
                .filter(|(conversation, owner, _)| matches(*conversation, *owner))
                .map(|(_, _, pid)| *pid)
                .collect()
        })
        .unwrap_or_default()
}

/// End the process tree of every registered command `matches` selects
/// (the waiting `run_command` then returns at once instead of running on,
/// invisibly, until its timeout). Returns how many were ended.
fn stop_matching(matches: impl Fn(i64, Owner) -> bool) -> usize {
    // Killed while holding the registry lock: a command still registered
    // has not finished `run_captured` (its guard unregisters under this
    // same lock), which narrows the window for signalling a reused pid.
    let Ok(running) = RUNNING.lock() else {
        return 0;
    };
    let mut ended = 0;
    for (_, _, pid) in running
        .iter()
        .filter(|(conversation, owner, _)| matches(*conversation, *owner))
    {
        kill_tree(*pid);
        ended += 1;
    }
    ended
}

/// Stop on a conversation (and a realm switch): end every command running
/// for it, the turn's and every subagent run's.
pub fn stop_conversation_commands(conversation_id: i64) -> usize {
    stop_matching(|conversation, _| conversation == conversation_id)
}

/// End only the commands `owner` runs in the conversation: a superseded or
/// aborted turn ends the turn's, a stopped subagent run ends its own.
pub fn stop_owner_commands(conversation_id: i64, owner: Owner) -> usize {
    stop_matching(|conversation, who| conversation == conversation_id && who == owner)
}

/// Ends the commands the conversation's turn is running when dropped
/// while armed: held by the chat stream task, so an aborted task (Stop, a
/// new send, a realm switch) does not leave its command running until the
/// timeout. Subagent runs' commands are not the turn's and keep running.
pub struct StopCommandsOnDrop {
    conversation_id: i64,
    armed: bool,
}

impl StopCommandsOnDrop {
    pub fn new(conversation_id: i64) -> Self {
        Self {
            conversation_id,
            armed: true,
        }
    }

    /// The task finished normally: nothing to stop.
    pub fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for StopCommandsOnDrop {
    fn drop(&mut self) {
        if self.armed {
            stop_owner_commands(self.conversation_id, Owner::Turn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_tree_kill_covers_descendants_and_forces() {
        assert_eq!(
            windows_tree_kill_args(4242),
            ["/PID", "4242", "/T", "/F"].map(String::from)
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_aborted_stream_task_ends_its_running_command() {
        // The stream task holds the guard; dropping it armed (task aborted)
        // ends the command running for its conversation at once.
        use std::os::unix::process::CommandExt;
        let runner = std::thread::spawn(|| {
            let _scope = ConversationScope::enter(Some(4040));
            let mut child = hidden_command("sh")
                .args(["-c", "sleep 60"])
                .process_group(0)
                .spawn()
                .expect("spawn");
            let _running = register_running(child.id());
            child.wait().expect("wait")
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while running_for(4040).is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        StopCommandsOnDrop::new(4041).disarm();
        drop(StopCommandsOnDrop::new(4041));
        assert_eq!(
            running_for(4040).len(),
            1,
            "another conversation is untouched"
        );
        let started = std::time::Instant::now();
        drop(StopCommandsOnDrop::new(4040));
        let status = runner.join().expect("join");
        assert!(!status.success(), "killed");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn running_commands_are_tracked_per_conversation_scope() {
        // Fake pids above i32::MAX: no real process can have them and
        // kill_tree ignores them on Unix, so a stray stop can never signal
        // a real process group.
        const FAKE: [u32; 4] = [4_000_000_001, 4_000_000_011, 4_000_000_012, 4_000_000_013];
        assert!(FAKE.iter().all(|pid| i32::try_from(*pid).is_err()));
        let outside = register_running(FAKE[0]);
        assert!(running_for(901).is_empty(), "no scope: not tracked");
        {
            let _scope = ConversationScope::enter(Some(901));
            let first = register_running(FAKE[1]);
            let _second = register_running(FAKE[2]);
            assert_eq!(running_for(901), vec![FAKE[1], FAKE[2]]);
            assert!(running_for(902).is_empty());
            drop(first);
            assert_eq!(running_for(901), vec![FAKE[2]]);
        }
        assert!(running_for(901).is_empty(), "guards unregister on drop");
        drop(outside);
        let _scope = ConversationScope::enter(Some(903));
        drop(register_running(FAKE[3]));
        assert!(running_for(903).is_empty());
    }

    #[test]
    fn running_commands_are_tracked_per_owner() {
        // Fake pids above i32::MAX (see the test above).
        const FAKE: [u32; 4] = [4_000_000_021, 4_000_000_022, 4_000_000_023, 4_000_000_024];
        let _scope = ConversationScope::enter(Some(911));
        let turn = register_running(FAKE[0]);
        let (first, second) = {
            let _owner = OwnerScope::enter(Owner::Run(1));
            let first = register_running(FAKE[1]);
            let _owner = OwnerScope::enter(Owner::Run(2));
            (first, register_running(FAKE[2]))
        };
        assert_eq!(running_for_owner(911, Owner::Turn), vec![FAKE[0]]);
        assert_eq!(running_for_owner(911, Owner::Run(1)), vec![FAKE[1]]);
        assert_eq!(running_for_owner(911, Owner::Run(2)), vec![FAKE[2]]);
        assert_eq!(running_for(911).len(), 3, "the conversation sees all three");
        let after = register_running(FAKE[3]);
        assert_eq!(
            running_for_owner(911, Owner::Turn),
            vec![FAKE[0], FAKE[3]],
            "the owner scope ended: back to the turn"
        );
        drop((turn, first, second, after));
        assert!(running_for(911).is_empty());
    }

    /// A `sleep 60` registered under `owner` in `conversation_id`, on its
    /// own thread; returns once it is registered. The thread answers
    /// whether the command exited successfully.
    #[cfg(unix)]
    fn spawn_owned(
        conversation_id: i64,
        owner: Owner,
    ) -> Result<std::thread::JoinHandle<Result<bool, String>>, String> {
        use std::os::unix::process::CommandExt;
        let runner = std::thread::spawn(move || {
            let _scope = ConversationScope::enter(Some(conversation_id));
            let _owner = OwnerScope::enter(owner);
            let mut child = hidden_command("sh")
                .args(["-c", "sleep 60"])
                .process_group(0)
                .spawn()
                .map_err(|err| err.to_string())?;
            let _running = register_running(child.id());
            child
                .wait()
                .map(|status| status.success())
                .map_err(|err| err.to_string())
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while running_for_owner(conversation_id, owner).is_empty() {
            if std::time::Instant::now() > deadline {
                return Err("the command never registered".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Ok(runner)
    }

    #[cfg(unix)]
    fn joined(runner: std::thread::JoinHandle<Result<bool, String>>) -> Result<bool, String> {
        runner
            .join()
            .map_err(|_| "the runner panicked".to_string())?
    }

    #[cfg(unix)]
    #[test]
    fn each_owner_stops_only_its_own_commands() -> Result<(), String> {
        let turn = spawn_owned(5050, Owner::Turn)?;
        let first = spawn_owned(5050, Owner::Run(1))?;
        let second = spawn_owned(5050, Owner::Run(2))?;

        // A superseded or aborted turn: only the turn's command ends.
        drop(StopCommandsOnDrop::new(5050));
        assert!(!joined(turn)?, "the turn's command was killed");
        assert_eq!(running_for_owner(5050, Owner::Run(1)).len(), 1);
        assert_eq!(running_for_owner(5050, Owner::Run(2)).len(), 1);

        // Stop on one run: only that run's command ends.
        assert_eq!(stop_owner_commands(5050, Owner::Run(1)), 1);
        assert!(!joined(first)?, "run 1's command was killed");
        assert_eq!(running_for_owner(5050, Owner::Run(2)).len(), 1);
        assert!(!second.is_finished(), "run 2's command keeps running");

        // Stop on the conversation: everything left ends.
        let turn = spawn_owned(5050, Owner::Turn)?;
        assert_eq!(stop_conversation_commands(5050), 2);
        assert!(!joined(turn)?);
        assert!(!joined(second)?);
        assert!(running_for(5050).is_empty());
        Ok(())
    }

    #[test]
    fn create_no_window_is_the_win32_value() {
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    }

    #[cfg(unix)]
    #[test]
    fn hidden_command_runs_a_normal_child() {
        let output = hidden_command("sh")
            .args(["-c", "echo ok"])
            .output()
            .expect("spawn");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "ok\n");
    }

    /// Every other module must spawn through `hidden_command`: a bare
    /// `Command::new` would flash a console window on Windows.
    #[test]
    fn no_module_spawns_without_the_hidden_helper() {
        fn scan(dir: &std::path::Path, offenders: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("read src") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    scan(&path, offenders);
                } else if path.extension().is_some_and(|ext| ext == "rs")
                    && path.file_name().is_some_and(|name| name != "process.rs")
                {
                    let text = std::fs::read_to_string(&path).expect("read file");
                    let needle = ["Command", "::new("].concat();
                    if text.contains(&needle) {
                        offenders.push(path.display().to_string());
                    }
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        scan(&src, &mut offenders);
        assert!(
            offenders.is_empty(),
            "spawn through process::hidden_command: {offenders:?}"
        );
    }
}
