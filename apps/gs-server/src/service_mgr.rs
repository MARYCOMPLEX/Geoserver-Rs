//! Native OS service unit generation and lifecycle management for Linux `systemd`
//! and Windows Service Control Manager (`sc.exe`) (`SRV-02`, `SRV-03`, `SRV-10`).

use crate::cli::ServiceCommand;
use gs_kernel::{GsError, GsResult};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Target platform format for service definition generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServicePlatform {
    LinuxSystemd,
    WindowsSc,
}

impl ServicePlatform {
    /// Detect the current operating system's native service manager.
    #[must_use]
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::WindowsSc
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self::LinuxSystemd
        }
    }
}

/// Parameters describing a registered GeoServer-RS system service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceInstallSpec {
    pub name: String,
    pub binary_path: PathBuf,
    pub config_path: Option<PathBuf>,
    pub data_dir: PathBuf,
    pub user: String,
    pub sandbox: bool,
}

/// Validate a service name to prevent path/command injection (`[A-Za-z0-9._-]`).
pub fn validate_service_name(name: &str) -> GsResult<()> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(GsError::Validation {
            message: format!(
                "invalid service name '{name}': allowed characters are A-Z, a-z, 0-9, '-', '_', '.' (max 64 chars)"
            ),
            locator: Some("name".to_owned()),
        });
    }
    Ok(())
}

/// Generate a hardened Linux `systemd` `.service` unit file (`SRV-03`, `SRV-10`).
pub fn generate_systemd_unit(spec: &ServiceInstallSpec) -> GsResult<String> {
    validate_service_name(&spec.name)?;
    let bin = spec.binary_path.display();
    let data_dir = spec.data_dir.display();

    let mut exec_args = format!("{bin} serve --data-dir \"{data_dir}\"");
    if let Some(ref cfg) = spec.config_path {
        exec_args.push_str(&format!(" --config \"{}\"", cfg.display()));
    }

    let sandbox_block = if spec.sandbox {
        format!(
            "NoNewPrivileges=true\n\
             PrivateTmp=true\n\
             ProtectSystem=strict\n\
             ProtectHome=true\n\
             ProtectKernelTunables=true\n\
             ProtectKernelModules=true\n\
             ProtectControlGroups=true\n\
             LockPersonality=true\n\
             RestrictSUIDSGID=true\n\
             CapabilityBoundingSet=\n\
             RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX\n\
             ReadWritePaths=\"{data_dir}\"\n"
        )
    } else {
        String::new()
    };

    Ok(format!(
        "[Unit]\n\
         Description=GeoServer-RS Geospatial Server ({name})\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         User={user}\n\
         Group={user}\n\
         WorkingDirectory=\"{data_dir}\"\n\
         ExecStart={exec_args}\n\
         Restart=on-failure\n\
         RestartSec=5s\n\
         TimeoutStopSec=30s\n\
         KillSignal=SIGTERM\n\
         LimitNOFILE=65536\n\
         {sandbox_block}\
         [Install]\n\
         WantedBy=multi-user.target\n",
        name = spec.name,
        user = spec.user,
    ))
}

/// Generate a Windows Service Control Manager (`sc.exe`) installation & recovery script (`SRV-02`).
pub fn generate_windows_service_script(spec: &ServiceInstallSpec) -> GsResult<String> {
    validate_service_name(&spec.name)?;
    let bin = spec.binary_path.display();
    let data_dir = spec.data_dir.display();
    let mut bin_path = format!("\\\"{bin}\\\" serve --data-dir \\\"{data_dir}\\\"");
    if let Some(ref cfg) = spec.config_path {
        bin_path.push_str(&format!(" --config \\\"{}\\\"", cfg.display()));
    }

    Ok(format!(
        "@echo off\r\n\
         REM GeoServer-RS Windows Service registration script\r\n\
         sc.exe create \"{name}\" binPath= \"{bin_path}\" start= auto DisplayName= \"GeoServer-RS ({name})\"\r\n\
         sc.exe description \"{name}\" \"GeoServer-RS clean-room geospatial server\"\r\n\
         sc.exe failure \"{name}\" reset= 86400 actions= restart/5000/restart/15000/restart/30000\r\n\
         sc.exe start \"{name}\"\r\n",
        name = spec.name,
    ))
}

/// Execute a `geoserver-rs service <action>` CLI command (`SRV-01`..`SRV-03`).
pub fn execute_service_command(
    action: &ServiceCommand,
    global_config: Option<&Path>,
) -> GsResult<String> {
    match action {
        ServiceCommand::Install {
            name,
            data_dir,
            user,
            output,
            dry_run,
            sandbox,
        } => {
            validate_service_name(name)?;
            let binary_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("gs-server"));
            let resolved_data_dir = data_dir
                .clone()
                .unwrap_or_else(|| PathBuf::from("./data_dir"));
            let spec = ServiceInstallSpec {
                name: name.clone(),
                binary_path,
                config_path: global_config.map(Path::to_path_buf),
                data_dir: resolved_data_dir,
                user: user.clone(),
                sandbox: *sandbox,
            };

            let platform = ServicePlatform::current();
            let rendered = match platform {
                ServicePlatform::LinuxSystemd => generate_systemd_unit(&spec)?,
                ServicePlatform::WindowsSc => generate_windows_service_script(&spec)?,
            };

            if let Some(out_path) = output {
                if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    fs::create_dir_all(parent).map_err(|e| GsError::Config {
                        message: format!(
                            "failed creating parent directory for '{}': {e}",
                            out_path.display()
                        ),
                    })?;
                }
                fs::write(out_path, rendered.as_bytes()).map_err(|e| GsError::Config {
                    message: format!(
                        "failed writing service definition to '{}': {e}",
                        out_path.display()
                    ),
                })?;
                return Ok(format!(
                    "Wrote service definition for '{}' to '{}'",
                    spec.name,
                    out_path.display()
                ));
            }

            if *dry_run {
                return Ok(rendered);
            }

            install_native_service(&spec, platform, &rendered)
        }
        ServiceCommand::Start { name, dry_run } => {
            validate_service_name(name)?;
            run_service_control(ServicePlatform::current(), "start", name, *dry_run)
        }
        ServiceCommand::Stop { name, dry_run } => {
            validate_service_name(name)?;
            run_service_control(ServicePlatform::current(), "stop", name, *dry_run)
        }
        ServiceCommand::Uninstall { name, dry_run } => {
            validate_service_name(name)?;
            run_service_control(ServicePlatform::current(), "uninstall", name, *dry_run)
        }
        ServiceCommand::Status { name } => {
            validate_service_name(name)?;
            run_service_control(ServicePlatform::current(), "status", name, false)
        }
    }
}

fn install_native_service(
    spec: &ServiceInstallSpec,
    platform: ServicePlatform,
    rendered: &str,
) -> GsResult<String> {
    match platform {
        ServicePlatform::LinuxSystemd => {
            let unit_path = PathBuf::from(format!("/etc/systemd/system/{}.service", spec.name));
            fs::write(&unit_path, rendered.as_bytes()).map_err(|e| GsError::Config {
                message: format!(
                    "failed writing systemd unit '{}' (run as root or use --output): {e}",
                    unit_path.display()
                ),
            })?;
            let reload = Command::new("systemctl").args(["daemon-reload"]).status();
            let enable = Command::new("systemctl")
                .args(["enable", &spec.name])
                .status();
            Ok(format!(
                "Installed systemd unit '{}' (daemon-reload: {:?}, enable: {:?})",
                unit_path.display(),
                reload.map(|s| s.success()),
                enable.map(|s| s.success())
            ))
        }
        ServicePlatform::WindowsSc => {
            let mut bin_cmd = format!(
                "\"{}\" serve --data-dir \"{}\"",
                spec.binary_path.display(),
                spec.data_dir.display()
            );
            if let Some(ref cfg) = spec.config_path {
                bin_cmd.push_str(&format!(" --config \"{}\"", cfg.display()));
            }
            let out = Command::new("sc.exe")
                .args([
                    "create",
                    &spec.name,
                    "binPath=",
                    &bin_cmd,
                    "start=",
                    "auto",
                ])
                .output()
                .map_err(|e| GsError::Internal {
                    message: format!("failed invoking sc.exe create: {e}"),
                })?;
            if !out.status.success() {
                return Err(GsError::Config {
                    message: format!(
                        "sc.exe create failed (run elevated or use --output): {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                });
            }
            Ok(format!("Registered Windows Service '{}'", spec.name))
        }
    }
}

fn run_service_control(
    platform: ServicePlatform,
    verb: &str,
    name: &str,
    dry_run: bool,
) -> GsResult<String> {
    let (program, args): (&str, Vec<String>) = match (platform, verb) {
        (ServicePlatform::LinuxSystemd, "start") => {
            ("systemctl", vec!["start".into(), name.into()])
        }
        (ServicePlatform::LinuxSystemd, "stop") => ("systemctl", vec!["stop".into(), name.into()]),
        (ServicePlatform::LinuxSystemd, "status") => (
            "systemctl",
            vec!["status".into(), "--no-pager".into(), name.into()],
        ),
        (ServicePlatform::LinuxSystemd, "uninstall") => {
            ("systemctl", vec!["disable".into(), "--now".into(), name.into()])
        }
        (ServicePlatform::WindowsSc, "start") => ("sc.exe", vec!["start".into(), name.into()]),
        (ServicePlatform::WindowsSc, "stop") => ("sc.exe", vec!["stop".into(), name.into()]),
        (ServicePlatform::WindowsSc, "status") => ("sc.exe", vec!["query".into(), name.into()]),
        (ServicePlatform::WindowsSc, "uninstall") => ("sc.exe", vec!["delete".into(), name.into()]),
        _ => {
            return Err(GsError::UnsupportedOperation {
                operation: format!("service.{verb}"),
                message: format!("unsupported service verb '{verb}'"),
            });
        }
    };

    if dry_run {
        return Ok(format!("[dry-run] {program} {}", args.join(" ")));
    }

    let output = Command::new(program)
        .args(&args)
        .output()
        .map_err(|e| GsError::Internal {
            message: format!("failed executing '{program}': {e}"),
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();

    if verb == "status" {
        return Ok(if !stdout.is_empty() { stdout } else { stderr });
    }

    if !output.status.success() {
        return Err(GsError::Internal {
            message: format!(
                "service command '{program} {}' failed (code {:?}): {}",
                args.join(" "),
                output.status.code(),
                if stderr.is_empty() { stdout } else { stderr }
            ),
        });
    }

    Ok(if stdout.is_empty() {
        format!("Service '{name}' {verb} succeeded")
    } else {
        stdout
    })
}
