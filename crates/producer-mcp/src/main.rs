use producer_mcp::{ProducerRunner, McpServer, MockProducerRunner, ProcessProducerRunner};
use obs_bridge::{LibObsBackend, MockBackend, ObsController, StudioBackend};
use std::io::{self, BufRead, Write};

fn serve<B: StudioBackend, R: ProducerRunner>(mut server: McpServer<B, R>) -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        if let Some(response) = server.handle_request(&line?) {
            writeln!(stdout, "{response}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}
fn run<B: StudioBackend>(backend: B, process: bool) -> Result<(), Box<dyn std::error::Error>> {
    let controller = ObsController::new(backend);
    let workflow_dir = std::env::var_os("PRODUCER_WORKFLOW_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute());
    if process {
        let runner = ProcessProducerRunner::from_env().map_err(io::Error::other)?;
        let server = if let Some(dir) = workflow_dir {
            McpServer::with_workflow_dir(controller, runner, dir).map_err(io::Error::other)?
        } else {
            McpServer::new(controller, runner)
        };
        serve(server)?;
    } else {
        let server = if let Some(dir) = workflow_dir {
            McpServer::with_workflow_dir(controller, MockProducerRunner::default(), dir)
                .map_err(io::Error::other)?
        } else {
            McpServer::new(controller, MockProducerRunner::default())
        };
        serve(server)?;
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.as_slice() == ["--studio"] {
        // Keep the capture runtime in the editor process. This subcommand
        // forwards stdio to the paired desktop implementation in this build.
        let executable = std::env::current_exe()?;
        let folder = executable
            .parent()
            .ok_or("Missing installation directory")?;
        let studio = folder.join(format!("producer{}", std::env::consts::EXE_SUFFIX));
        if !std::fs::symlink_metadata(&studio).is_ok_and(|entry| entry.is_file()) {
            return Err("Keep producer alongside producer-mcp to use --studio.".into());
        }
        let status = std::process::Command::new(studio)
            .arg("--studio-mcp")
            .status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        eprintln!("producer-mcp --studio\nConnect via the desktop's temporary Connected apps grant. Use this flag by itself.");
        eprintln!("producer-mcp [--real] [--process-producer]\nDefault: mock studio and runner. --real initializes a separate libobs session. --process-producer requires PRODUCER_SCRIPT; optional PRODUCER_PYTHON.");
        return Ok(());
    }
    if args
        .iter()
        .any(|a| a != "--real" && a != "--process-producer")
    {
        return Err("unknown argument; use --help".into());
    }
    let process = args.iter().any(|a| a == "--process-producer");
    if args.iter().any(|a| a == "--real") {
        run(LibObsBackend::load_default()?, process)
    } else {
        run(MockBackend::default(), process)
    }
}
