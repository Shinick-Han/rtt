//! Process ownership for CLI reply turns and session discovery.

use std::io;

use rtt_llm::{CliProcessSpawner, ProcessTreeHandle, SpawnSpec, SpawnedPipes};

/// Starts a CLI suspended on Windows so all descendants belong to one job.
#[derive(Default)]
pub struct Win32ProcessSpawner;

impl Win32ProcessSpawner {
    /// Creates a stateless spawner. Each invocation owns its own process tree.
    pub fn new() -> Self {
        Self
    }
}

impl CliProcessSpawner for Win32ProcessSpawner {
    fn spawn_piped(
        &self,
        spec: &SpawnSpec,
    ) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)> {
        #[cfg(windows)]
        return win::spawn(spec);
        #[cfg(not(windows))]
        rtt_llm::StdProcessSpawner.spawn_piped(spec)
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::fs::File;
    use std::mem::{size_of, size_of_val};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::ExitStatusExt;
    use std::process::ExitStatus;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    };
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::System::JobObjects::*;
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::*;

    fn raw(h: &OwnedHandle) -> HANDLE {
        HANDLE(h.as_raw_handle())
    }

    struct Tree {
        handles: Option<(OwnedHandle, OwnedHandle)>,
    }

    impl ProcessTreeHandle for Tree {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            let Some((_, process)) = &self.handles else {
                return Ok(Some(ExitStatus::from_raw(1)));
            };
            // Check process signaling first so a real exit code of 259 (STILL_ACTIVE) is never misread.
            // SAFETY: The process handle is owned for this call.
            let wait = unsafe { WaitForSingleObject(raw(process), 0) };
            if wait == WAIT_TIMEOUT {
                return Ok(None);
            }
            if wait != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            let mut code = 0;
            // SAFETY: The process has signaled exit and code is writable.
            unsafe { GetExitCodeProcess(raw(process), &mut code)? };
            Ok(Some(ExitStatus::from_raw(code)))
        }

        fn terminate_tree(&mut self) {
            if let Some((job, _process)) = self.handles.take() {
                // SAFETY: This anonymous job belongs exclusively to this invocation.
                unsafe {
                    let _ = TerminateJobObject(raw(&job), 1);
                }
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            self.terminate_tree();
        }
    }

    fn pipe(parent_reads: bool) -> io::Result<(OwnedHandle, OwnedHandle)> {
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            bInheritHandle: true.into(),
            ..Default::default()
        };
        let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
        // SAFETY: CreatePipe initializes two distinct handles, each adopted exactly once.
        let (read, write) = unsafe {
            CreatePipe(&mut read, &mut write, Some(&attrs), 0)?;
            (
                OwnedHandle::from_raw_handle(read.0),
                OwnedHandle::from_raw_handle(write.0),
            )
        };
        let (parent, child) = if parent_reads {
            (read, write)
        } else {
            (write, read)
        };
        // SAFETY: Only the child end may be inherited, especially for stdin EOF.
        unsafe { SetHandleInformation(raw(&parent), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))? };
        Ok((parent, child))
    }

    fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = value.encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Embedded NUL in process input",
            ));
        }
        units.push(0);
        Ok(units)
    }

    fn command_line(spec: &SpawnSpec) -> io::Result<Vec<u16>> {
        const QUOTE: u16 = b'"' as u16;
        const SLASH: u16 = b'\\' as u16;
        let mut line = vec![QUOTE];
        line.extend(spec.program.as_os_str().encode_wide());
        line.push(QUOTE);
        for arg in &spec.args {
            line.extend([b' ' as u16, QUOTE]);
            // CRT argv parsing doubles backslashes only before a quote (including the closing one).
            let mut slashes = 0;
            for unit in arg.encode_wide() {
                if unit == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Embedded NUL in argument",
                    ));
                }
                if unit == QUOTE {
                    line.extend(std::iter::repeat_n(SLASH, slashes + 1));
                }
                line.push(unit);
                slashes = if unit == SLASH { slashes + 1 } else { 0 };
            }
            line.extend(std::iter::repeat_n(SLASH, slashes));
            line.push(QUOTE);
        }
        line.push(0);
        Ok(line)
    }

    fn env_key_ordinal(key: &OsStr) -> Vec<u16> {
        key.encode_wide()
            .map(|u| {
                char::from_u32(u32::from(u))
                    .and_then(|c| {
                        let mut up = c.to_uppercase();
                        match (up.next(), up.next()) {
                            (Some(only), None) if (only as u32) <= u32::from(u16::MAX) => {
                                Some(only as u16)
                            }
                            _ => None,
                        }
                    })
                    .unwrap_or(u)
            })
            .collect()
    }

    pub(super) fn environment(spec: &SpawnSpec) -> io::Result<Option<Vec<u16>>> {
        if spec.env.is_empty() {
            return Ok(None);
        }
        let mut vars = BTreeMap::new();
        for (key, value) in std::env::vars_os().chain(spec.env.iter().cloned()) {
            vars.insert(env_key_ordinal(&key), (key, value));
        }
        let mut block = Vec::new();
        for (mut key, value) in vars.into_values() {
            key.push("=");
            key.push(value);
            block.extend(wide(&key)?);
        }
        block.push(0);
        Ok(Some(block))
    }

    pub(super) fn spawn(
        spec: &SpawnSpec,
    ) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)> {
        let program = wide(spec.program.as_os_str())?;
        let mut line = command_line(spec)?;
        let cwd = spec.cwd.as_ref().map(|p| wide(p.as_os_str())).transpose()?;
        let env = environment(spec)?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: The anonymous job returns a new handle. The class matches the limits buffer.
        let job = unsafe {
            let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;
            job
        };
        let (stdin, input) = pipe(false)?;
        let (stdout, output) = pipe(true)?;
        let (stderr, error) = pipe(true)?;
        let handles = [raw(&input), raw(&output), raw(&error)];
        let mut info = PROCESS_INFORMATION::default();
        // A reply and discovery can spawn concurrently. Limit inheritance to this child's pipes.
        // SAFETY: The first call queries storage size. The aligned list, handles and UTF-16
        // buffers stay live until CreateProcessW returns. Delete the list even on failure.
        unsafe {
            let mut bytes = 0;
            let _ = InitializeProcThreadAttributeList(None, 1, None, &mut bytes);
            let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 1, None, &mut bytes)?;
            let startup = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: size_of::<STARTUPINFOEXW>() as u32,
                    dwFlags: STARTF_USESTDHANDLES,
                    hStdInput: handles[0],
                    hStdOutput: handles[1],
                    hStdError: handles[2],
                    ..Default::default()
                },
                lpAttributeList: list,
            };
            let result = UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(handles.as_ptr().cast()),
                size_of_val(&handles),
                None,
                None,
            )
            .and_then(|()| {
                CreateProcessW(
                    PCWSTR(program.as_ptr()),
                    Some(PWSTR(line.as_mut_ptr())),
                    None,
                    None,
                    true,
                    CREATE_SUSPENDED
                        | CREATE_NO_WINDOW
                        | CREATE_UNICODE_ENVIRONMENT
                        | EXTENDED_STARTUPINFO_PRESENT,
                    env.as_ref().map(|v| v.as_ptr().cast()),
                    cwd.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
                    (&raw const startup).cast(),
                    &mut info,
                )
            });
            drop((input, output, error));
            DeleteProcThreadAttributeList(list);
            result?;
        }
        // SAFETY: CreateProcessW transferred these handles to us. The suspended thread
        // cannot start descendants before assignment. Both failure paths stop the child.
        let process = unsafe {
            let process = OwnedHandle::from_raw_handle(info.hProcess.0);
            let thread = OwnedHandle::from_raw_handle(info.hThread.0);
            if let Err(err) = AssignProcessToJobObject(raw(&job), raw(&process)) {
                let _ = TerminateProcess(raw(&process), 1);
                return Err(err.into());
            }
            if ResumeThread(raw(&thread)) == u32::MAX {
                let err = io::Error::last_os_error();
                let _ = TerminateJobObject(raw(&job), 1);
                return Err(err);
            }
            process
        };
        Ok((
            Box::new(Tree {
                handles: Some((job, process)),
            }),
            SpawnedPipes {
                stdin: Box::new(File::from(stdin)),
                stdout: Box::new(File::from(stdout)),
                stderr: Box::new(File::from(stderr)),
            },
        ))
    }
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use super::*;
    use std::env;
    use std::io::{BufRead, BufReader, Read};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, CREATE_NO_WINDOW, PROCESS_SYNCHRONIZE,
    };

    const CHILD: &str = "process_tree::tests::child";
    const MODE: &str = "RTT_WIN32_JOB_TEST_MODE";
    const INPUT: &str = "first line\n둘째 줄 🌍\nlast line\n";
    const ARGS: [&str; 3] = ["", "spaced path\\", "quote\\\"here"];

    #[test]
    fn child() {
        match env::var(MODE).as_deref() {
            Ok("stdin") => {
                let mut text = String::new();
                io::stdin().read_to_string(&mut text).unwrap();
                assert_eq!(text, INPUT);
                assert_eq!(env::args().skip(4).collect::<Vec<_>>(), ARGS);
                eprintln!("EOF");
            }
            Ok("env") => {
                assert_eq!(env::var("TEMP").unwrap(), "테스트 folder");
                assert!(env::var_os("SystemRoot").is_some());
                assert_eq!(
                    env::current_dir().unwrap(),
                    env::current_exe().unwrap().parent().unwrap()
                );
                eprintln!("env");
            }
            Ok("exit259") => {
                std::process::exit(259);
            }
            Ok("parent") => {
                let mut grandchild = Command::new(env::current_exe().unwrap())
                    .args(["--exact", CHILD, "--nocapture"])
                    .env(MODE, "sleep")
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .spawn()
                    .unwrap();
                eprintln!("{} {}", std::process::id(), grandchild.id());
                grandchild.wait().unwrap();
            }
            Ok("sleep") => thread::sleep(Duration::from_secs(30)),
            _ => {}
        }
    }

    fn spawn(mode: &str) -> (Box<dyn ProcessTreeHandle>, SpawnedPipes) {
        let program = env::current_exe().unwrap();
        let mut spec = SpawnSpec {
            cwd: Some(program.parent().unwrap().to_owned()),
            program,
            args: ["--exact", CHILD, "--nocapture"].map(Into::into).into(),
            env: vec![(MODE.into(), mode.into())],
        };
        if mode == "stdin" {
            spec.args.extend(ARGS.map(std::ffi::OsString::from));
        } else if mode == "env" {
            spec.env.push(("Temp".into(), "테스트 folder".into()));
        }
        Win32ProcessSpawner::new().spawn_piped(&spec).unwrap()
    }

    fn expect_exit(mut tree: Box<dyn ProcessTreeHandle>, mut pipes: SpawnedPipes, marker: &str) {
        drop(pipes.stdin);
        let start = Instant::now();
        loop {
            if let Some(status) = tree.try_wait().unwrap() {
                let mut err = String::new();
                pipes.stderr.read_to_string(&mut err).unwrap();
                assert!(status.success(), "{err}");
                assert_eq!(err.trim(), marker);
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "child did not exit after stdin EOF"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn multiline_stdin_eof_and_quoted_arguments() {
        let (tree, mut pipes) = spawn("stdin");
        pipes.stdin.write_all(INPUT.as_bytes()).unwrap();
        expect_exit(tree, pipes, "EOF");
    }

    #[test]
    fn environment_override_is_process_local() {
        let before = env::var_os("TEMP");
        let (tree, pipes) = spawn("env");
        expect_exit(tree, pipes, "env");
        assert_eq!(env::var_os("TEMP"), before);
    }

    #[test]
    fn terminate_and_drop_stop_parent_and_grandchild() {
        for explicit in [true, false] {
            let (mut tree, pipes) = spawn("parent");
            let line = BufReader::new(pipes.stderr)
                .lines()
                .next()
                .unwrap()
                .unwrap();
            let ids: Vec<u32> = line
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            assert_eq!(ids.len(), 2);
            assert_ne!(ids[0], ids[1]);
            assert!(tree.try_wait().unwrap().is_none());
            // SAFETY: Open wait-only handles while both processes are live to avoid PID reuse.
            let witnesses: Vec<_> = ids
                .into_iter()
                .map(|id| unsafe {
                    let h = OpenProcess(PROCESS_SYNCHRONIZE, false, id).unwrap();
                    let owned = OwnedHandle::from_raw_handle(h.0);
                    assert_eq!(WaitForSingleObject(h, 0), WAIT_TIMEOUT);
                    owned
                })
                .collect();
            let start = Instant::now();
            if explicit {
                tree.terminate_tree();
            }
            drop(tree);
            for h in witnesses {
                let remaining = Duration::from_secs(2).saturating_sub(start.elapsed());
                // SAFETY: The witness handle remains open for the entire wait.
                let result = unsafe {
                    WaitForSingleObject(HANDLE(h.as_raw_handle()), remaining.as_millis() as u32)
                };
                assert_eq!(result, WAIT_OBJECT_0);
            }
            assert!(start.elapsed() < Duration::from_secs(2));
        }
    }

    #[test]
    fn exit_code_259_is_reported_as_exited() {
        let (mut tree, _pipes) = spawn("exit259");
        let start = Instant::now();
        loop {
            if let Some(status) = tree.try_wait().unwrap() {
                assert_eq!(status.code(), Some(259));
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "child with exit code 259 was mistaken for STILL_ACTIVE"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn ordinal_env_keys_preserve_sharp_s_and_fold_ascii() {
        let spec = SpawnSpec {
            env: vec![
                ("Straße".into(), "one".into()),
                ("STRASSE".into(), "two".into()),
                ("rtt_case_key".into(), "first".into()),
                ("RTT_CASE_KEY".into(), "second".into()),
            ],
            ..Default::default()
        };
        let block = win::environment(&spec).unwrap().unwrap();
        let text = String::from_utf16_lossy(&block);
        let entries: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
        assert!(entries.contains(&"Straße=one"));
        assert!(entries.contains(&"STRASSE=two"));
        assert!(entries.contains(&"RTT_CASE_KEY=second"));
        assert!(!entries.iter().any(|e| e.starts_with("rtt_case_key=")));
    }
}
