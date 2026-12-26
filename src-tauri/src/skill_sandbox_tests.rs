use super::*;
use std::cell::RefCell;
use std::net::TcpListener;

struct Fixture {
    dir: WorkDir,
    python: PathBuf,
    script: PathBuf,
    stdout: PathBuf,
    stderr: PathBuf,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let interpreter = std::env::var("WORKBENCH_SANDBOX_TEST_PYTHON")
            .expect("set WORKBENCH_SANDBOX_TEST_PYTHON to a local CPython 3 installation");
        let dir = workdir().unwrap();
        for name in ["python", "packages", "input", "output", "temp"] {
            fs::create_dir(dir.0.join(name)).unwrap();
        }
        let python = stage_python(&interpreter, &dir.0.join("python"), &|| true).unwrap();
        let script = dir.0.join("packages").join("test_fixture.py");
        fs::write(&script, source).unwrap();
        let stdout = dir.0.join("stdout");
        let stderr = dir.0.join("stderr");
        Self {
            dir,
            python,
            script,
            stdout,
            stderr,
        }
    }

    fn run(
        &self,
        argv: &[String],
        outputs: &[(String, PathBuf)],
        live: &impl Fn() -> bool,
    ) -> Result<u32, String> {
        launch(
            &self.dir.0,
            &self.python,
            &self.script,
            argv,
            &self.stdout,
            &self.stderr,
            outputs,
            live,
        )
    }

    fn assert_success(&self, result: Result<u32, String>) {
        assert_eq!(
            result,
            Ok(0),
            "fixture stderr: {}",
            fs::read_to_string(&self.stderr).unwrap_or_default()
        );
    }
}

#[test]
#[ignore = "requires Windows and a local CPython fixture"]
fn container_allows_staged_file_io_and_blocks_external_file_and_network() {
    let fixture = Fixture::new(
        r#"
from pathlib import Path
import socket
import sys

source, output, private, port = sys.argv[1:]
data = Path(source).read_text(encoding='utf-8')
Path(output).write_text(data.upper(), encoding='utf-8')
try:
    Path(private).read_text(encoding='utf-8')
except PermissionError:
    print('external-file-denied')
else:
    raise AssertionError('external fixture file was readable')

try:
    with socket.create_connection(('127.0.0.1', int(port)), timeout=2):
        raise AssertionError('loopback fixture accepted a connection')
except (PermissionError, TimeoutError):
    print('loopback-denied')
print(data)
"#,
    );
    let external = workdir().unwrap();
    let private = external.0.join("private-fixture.txt");
    let uploaded = fixture.dir.0.join("input").join("staged.txt");
    let output = fixture.dir.0.join("output").join("result.txt");
    fs::write(&private, "private fixture data").unwrap();
    fs::write(&uploaded, "staged fixture data").unwrap();
    File::create_new(&output).unwrap();
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let control = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (accepted, _) = listener.accept().unwrap();
    drop((control, accepted));
    listener.set_nonblocking(true).unwrap();
    let argv = [
        short_path(&uploaded),
        short_path(&output),
        short_path(&private),
        listener.local_addr().unwrap().port().to_string(),
    ];
    fixture.assert_success(fixture.run(&argv, &[("sample".to_owned(), output.clone())], &|| true));
    let stdout = fs::read_to_string(&fixture.stdout).unwrap();
    assert!(stdout.contains("external-file-denied"));
    assert!(stdout.contains("loopback-denied"));
    assert!(stdout.contains("staged fixture data"));
    assert_eq!(fs::read_to_string(output).unwrap(), "STAGED FIXTURE DATA");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

const PROCESS_FIXTURE: &str = r#"
import os
import subprocess
import sys
import time

child = subprocess.Popen([sys.executable, '-E', '-s', '-B', '-c', 'import time; time.sleep(120)'],
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
print(f'{os.getpid()} {child.pid}', flush=True)
time.sleep(120)
"#;

fn capture_processes(stdout: &Path) -> Option<(Native, Native)> {
    let pids = fs::read_to_string(stdout).ok()?;
    let mut pids = pids.split_whitespace().map(str::parse::<u32>);
    let parent = pids.next()?.ok()?;
    let child = pids.next()?.ok()?;
    unsafe {
        let parent = Native(OpenProcess(PROCESS_SYNCHRONIZE, false, parent).ok()?);
        let child = Native(OpenProcess(PROCESS_SYNCHRONIZE, false, child).ok()?);
        Some((parent, child))
    }
}

fn exercise_cleanup(cancel: bool) {
    let fixture = Fixture::new(PROCESS_FIXTURE);
    let processes = RefCell::new(None);
    let result = fixture.run(&[], &[], &|| {
        if processes.borrow().is_none() {
            *processes.borrow_mut() = capture_processes(&fixture.stdout);
        }
        !cancel || processes.borrow().is_none()
    });
    let stderr = fs::read_to_string(&fixture.stderr).unwrap_or_default();
    let (parent, child) = processes
        .into_inner()
        .unwrap_or_else(|| panic!("fixture did not start both processes: {result:?}\n{stderr}"));
    assert_eq!(
        result,
        Err(if cancel {
            "本轮技能授权已结束"
        } else {
            "技能脚本执行超时"
        }
        .to_owned())
    );
    assert_eq!(unsafe { WaitForSingleObject(parent.0, 0) }, WAIT_OBJECT_0);
    assert_eq!(unsafe { WaitForSingleObject(child.0, 0) }, WAIT_OBJECT_0);
}

#[test]
#[ignore = "requires Windows and a local CPython fixture"]
fn container_cancellation_reaps_parent_and_child() {
    exercise_cleanup(true);
}

#[test]
#[ignore = "requires Windows and a local CPython fixture"]
fn container_timeout_reaps_parent_and_child() {
    exercise_cleanup(false);
}
