//! CoolerControl device service plugin for the Corsair ONE i600 cooling controller.
//!
//! The controller (USB 1b1c:0d27) runs its fan curve in firmware but needs the host to
//! report CPU and GPU temperatures. Without reports it falls back to full fan speed.
//! This plugin sends those reports twice a second and exposes the values to CoolerControl.
//! See PROTOCOL.md for how the protocol was worked out.

mod feeder;

use feeder::Shared;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::net::UnixListener;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::{Request, Response, Status};

pub mod coolercontrol {
    pub mod models {
        pub mod v1 {
            tonic::include_proto!("coolercontrol.models.v1");
        }
    }
    pub mod device_service {
        pub mod v1 {
            tonic::include_proto!("coolercontrol.device_service.v1");
        }
    }
}

use coolercontrol::device_service::v1 as ds;
use coolercontrol::models::v1 as m;
use ds::device_service_server::{DeviceService, DeviceServiceServer};

const DEVICE_ID: &str = "corsair-one-i600";
const DEFAULT_SOCKET: &str = "/tmp/corsair-one-i600.sock";
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Plugin {
    shared: Arc<Shared>,
    started: Instant,
}

fn check_device(id: &str) -> Result<(), Status> {
    if id == DEVICE_ID {
        Ok(())
    } else {
        Err(Status::not_found(format!("unknown device '{id}'")))
    }
}

fn no_channels() -> Status {
    Status::unimplemented(
        "this controller sets fan speeds itself from the reported temperatures; \
         it has no channels to control",
    )
}

#[tonic::async_trait]
impl DeviceService for Plugin {
    async fn health(
        &self,
        _: Request<ds::HealthRequest>,
    ) -> Result<Response<ds::HealthResponse>, Status> {
        let status = if feeder::controller_present() {
            ds::health_response::Status::Ok
        } else {
            ds::health_response::Status::Warning
        };
        Ok(Response::new(ds::HealthResponse {
            name: "Corsair ONE i600".into(),
            version: VERSION.into(),
            status: status as i32,
            uptime_seconds: self.started.elapsed().as_secs(),
        }))
    }

    async fn list_devices(
        &self,
        _: Request<ds::ListDevicesRequest>,
    ) -> Result<Response<ds::ListDevicesResponse>, Status> {
        let snap = self.shared.snapshot();
        let temps = [
            ("cpu", "CPU (sent to controller)", 1),
            ("gpu", "GPU (sent to controller)", 2),
        ]
        .into_iter()
        .map(|(k, label, number)| {
            (
                k.to_string(),
                m::TempInfo {
                    label: label.into(),
                    number,
                },
            )
        })
        .collect();
        let device = m::Device {
            id: DEVICE_ID.into(),
            name: "Corsair ONE i600 Cooling".into(),
            uid_info: snap.serial.clone(),
            info: Some(m::DeviceInfo {
                channels: Default::default(),
                temps,
                lighting_speeds: vec![],
                temp_min: Some(0.0),
                temp_max: Some(110.0),
                profile_min_length: None,
                profile_max_length: None,
                model: Some("Corsair ONE i600 cooling system (1b1c:0d27)".into()),
                driver_info: Some(m::DriverInfo {
                    name: Some("corsair-one-i600 plugin".into()),
                    version: Some(VERSION.into()),
                    locations: snap.device_path.into_iter().collect(),
                }),
            }),
        };
        Ok(Response::new(ds::ListDevicesResponse {
            devices: vec![device],
        }))
    }

    async fn initialize_device(
        &self,
        req: Request<ds::InitializeDeviceRequest>,
    ) -> Result<Response<ds::InitializeDeviceResponse>, Status> {
        check_device(&req.into_inner().device_id)?;
        Ok(Response::new(ds::InitializeDeviceResponse {}))
    }

    async fn shutdown(
        &self,
        _: Request<ds::ShutdownRequest>,
    ) -> Result<Response<ds::ShutdownResponse>, Status> {
        // Keep feeding temperatures: stopping would send the fans back to full speed.
        // The process ends when its service is stopped.
        Ok(Response::new(ds::ShutdownResponse {}))
    }

    async fn status(
        &self,
        req: Request<ds::StatusRequest>,
    ) -> Result<Response<ds::StatusResponse>, Status> {
        check_device(&req.into_inner().device_id)?;
        let (cpu, gpu) = self.shared.reported_temps();
        let status = [("cpu", cpu), ("gpu", gpu)]
            .into_iter()
            .map(|(id, t)| m::Status {
                id: id.into(),
                metric: Some(m::status::Metric::Temp(f64::from(t))),
            })
            .collect();
        Ok(Response::new(ds::StatusResponse { status }))
    }

    async fn reset_channel(
        &self,
        _: Request<ds::ResetChannelRequest>,
    ) -> Result<Response<ds::ResetChannelResponse>, Status> {
        Err(no_channels())
    }

    async fn enable_manual_fan_control(
        &self,
        _: Request<ds::EnableManualFanControlRequest>,
    ) -> Result<Response<ds::EnableManualFanControlResponse>, Status> {
        Err(no_channels())
    }

    async fn fixed_duty(
        &self,
        _: Request<ds::FixedDutyRequest>,
    ) -> Result<Response<ds::FixedDutyResponse>, Status> {
        Err(no_channels())
    }

    async fn speed_profile(
        &self,
        _: Request<ds::SpeedProfileRequest>,
    ) -> Result<Response<ds::SpeedProfileResponse>, Status> {
        Err(no_channels())
    }

    async fn lighting(
        &self,
        _: Request<ds::LightingRequest>,
    ) -> Result<Response<ds::LightingResponse>, Status> {
        Err(Status::unimplemented("lighting is not supported"))
    }

    async fn lcd(&self, _: Request<ds::LcdRequest>) -> Result<Response<ds::LcdResponse>, Status> {
        Err(Status::unimplemented("no LCD"))
    }

    async fn custom_function_one(
        &self,
        _: Request<ds::CustomFunctionOneRequest>,
    ) -> Result<Response<ds::CustomFunctionOneResponse>, Status> {
        Err(Status::unimplemented("not supported"))
    }
}

async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = term.recv() => {},
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut socket = PathBuf::from(DEFAULT_SOCKET);
    let mut feed_only = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => socket = args.next().ok_or("--socket needs a path")?.into(),
            "--feed-only" => feed_only = true,
            "--version" => {
                println!("corsair-one-i600 {VERSION}");
                return Ok(());
            }
            "-h" | "--help" => {
                println!(
                    "corsair-one-i600 {VERSION}\n\
                     CoolerControl device plugin for the Corsair ONE i600 cooling controller.\n\n\
                     Options:\n  \
                     --socket PATH  gRPC Unix socket (default {DEFAULT_SOCKET})\n  \
                     --feed-only    only feed temperatures, no CoolerControl connection\n  \
                     --version      print version"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }

    let shared = Arc::new(Shared::default());
    feeder::spawn(shared.clone());

    if feed_only {
        shutdown_signal().await;
        return Ok(());
    }

    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    eprintln!("corsair-one-i600 {VERSION}: listening on {}", socket.display());
    let plugin = Plugin {
        shared,
        started: Instant::now(),
    };
    tonic::transport::Server::builder()
        .add_service(DeviceServiceServer::new(plugin))
        .serve_with_incoming_shutdown(UnixListenerStream::new(listener), shutdown_signal())
        .await?;
    let _ = std::fs::remove_file(&socket);
    Ok(())
}
