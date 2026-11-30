use std::time::Instant;
use tdm_core::v2::processing::supervisor::{ProcessSupervisor, WinJobObject};

#[tokio::main]
async fn main() {
    println!("=== FFmpeg Process Supervision Microsecond Window Timing ===");
    let mut timings = Vec::new();

    let ffmpeg = tdm_core::resolver::discovery::find_ffmpeg()
        .or_else(|| {
            let p = std::path::PathBuf::from("resources/bin/ffmpeg.exe");
            if p.exists() {
                Some(p)
            } else {
                None
            }
        })
        .expect("ffmpeg must be found");

    for _ in 0..50 {
        let job = WinJobObject::new().expect("Job object failed");
        let mut cmd = tokio::process::Command::new(&ffmpeg);
        cmd.arg("-version");
        cmd.creation_flags(0x08000000);
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());

        let t0 = Instant::now();
        let mut child = cmd.spawn().expect("Spawn failed");
        let spawn_duration = t0.elapsed();

        let t1 = Instant::now();
        job.assign_child(&child).expect("Assign child failed");
        let assign_duration = t1.elapsed();

        timings.push((spawn_duration.as_micros(), assign_duration.as_micros()));
        let _ = child.wait().await;
    }

    let avg_spawn = timings.iter().map(|(s, _)| *s).sum::<u128>() / timings.len() as u128;
    let avg_assign = timings.iter().map(|(_, a)| *a).sum::<u128>() / timings.len() as u128;
    let min_assign = timings.iter().map(|(_, a)| *a).min().unwrap();
    let max_assign = timings.iter().map(|(_, a)| *a).max().unwrap();

    println!("Iterations: {}", timings.len());
    println!("Average Command::spawn() time: {} µs", avg_spawn);
    println!(
        "Average AssignProcessToJobObject() window: {} µs",
        avg_assign
    );
    println!("Min AssignProcessToJobObject() window: {} µs", min_assign);
    println!("Max AssignProcessToJobObject() window: {} µs", max_assign);
    println!("Classification: RACE_MITIGATED_NOT_ELIMINATED");
}
