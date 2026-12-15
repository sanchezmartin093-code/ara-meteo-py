//! Out-of-process ingestion worker.
//!
//! Runs the same ingestion cycle as `clima-server` but without Axum or any public
//! listener. Deploy it from cron/systemd (`clima-ingest --once`) and start the web
//! server with `ARA_INGEST_SCRIPTS=0`: the public binary then only reads validated
//! artifacts from `datos/archive/` and never spawns Rscript.
//!
//! Usage:
//!   clima-ingest --once   # one cycle, then exit (cron-friendly)
//!   clima-ingest --loop   # cycle every 10 minutes

#[allow(dead_code)]
#[path = "../archive.rs"]
mod archive;
#[allow(dead_code)]
#[path = "../http.rs"]
mod http;
#[allow(dead_code)]
#[path = "../ingest.rs"]
mod ingest;
#[allow(dead_code)]
#[path = "../surface.rs"]
mod surface;

use std::sync::Arc;
use std::time::Duration;

use archive::ArchiveStore;
use ingest::{
    check_border_radars, initial_goes_motion, initial_goes_numeric, initial_live_stations,
    initial_sources, load_pressure_history, refresh_goes_live, refresh_goes_products,
    refresh_nwp_ecmwf, refresh_nwp_gefs, refresh_nwp_gfs, refresh_optical_flow, refresh_wrf_smn,
    run_ingest_cycle, SharedNwp,
};
use surface::RainHistory;
use tokio::sync::RwLock;

#[tokio::main]
async fn main() {
    let loop_mode = std::env::args().any(|arg| arg == "--loop");
    let store = ArchiveStore::from_env();
    let sources = initial_sources();
    let live_stations = initial_live_stations();
    let now_sec = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let history = Arc::new(RwLock::new(load_pressure_history(&store, now_sec)));
    let rain_history = Arc::new(RwLock::new(RainHistory::default()));
    let nwp_data: SharedNwp = Arc::new(RwLock::new(None));
    let goes_numeric = initial_goes_numeric();
    let goes_motion = initial_goes_motion();

    println!(
        "clima-ingest starting (mode={}, archive={})",
        if loop_mode { "loop" } else { "once" },
        store.root.display()
    );

    loop {
        run_ingest_cycle(&store, &sources, &live_stations, &history, &rain_history).await;
        check_border_radars(&sources).await;
        refresh_goes_live(&store).await;
        refresh_goes_products(&store, &sources, &goes_numeric).await;
        refresh_optical_flow(&store, &goes_motion).await;
        refresh_nwp_gfs(&store, &sources, &nwp_data).await;
        refresh_nwp_gefs(&store, &sources, &nwp_data).await;
        refresh_wrf_smn(&store, &sources, &nwp_data).await;
        refresh_nwp_ecmwf(&store, &sources, &nwp_data).await;

        if !loop_mode {
            break;
        }
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}
