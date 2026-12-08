//! A stand-in for yt-dlp, used only by tests. It never uses the network. The video ID decides
//! what it does. `cargo test` builds it automatically, and it isn't included in the app.

use std::path::PathBuf;
use std::process::{exit, Command};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let value = |flag: &str| {
        let index = args.iter().position(|arg| arg == flag);
        index.and_then(|i| args.get(i + 1)).cloned()
    };
    let broken_marker = std::env::current_exe().unwrap().with_extension("broken");

    if has("child") {
        std::thread::sleep(Duration::from_secs(120));
        return;
    }
    if has("--version") {
        if broken_marker.exists() {
            exit(1);
        }
        println!("2000.01.01");
        return;
    }
    if has("--update") {
        std::fs::write(broken_marker, "").unwrap();
        return;
    }

    for flag in [
        "--ignore-config",
        "--no-plugin-dirs",
        "--no-playlist",
        "--no-remote-components",
    ] {
        assert!(has(flag), "missing {flag}");
    }
    // The URL must be last, right after "--".
    let [.., separator, url] = args.as_slice() else {
        panic!("missing URL");
    };
    assert_eq!(separator, "--");
    let id = url
        .strip_prefix("https://www.youtube.com/watch?v=")
        .expect("unexpected URL");
    let work = PathBuf::from(value("--paths").unwrap());
    let meta = |id: &str, title: &str| {
        println!(
            r#"HUSH-META {{"id":"{id}","title":"{title}","artist":null,"channel":"아이유 - Topic"}}"#
        );
    };

    match &id[..id.len() - 4] {
        "success" => {
            meta(id, r"밤: 편지?");
            println!("HUSH-PROGRESS   0.0%");
            println!("HUSH-PROGRESS  50.0%");
            println!("HUSH-PROGRESS 100.0%");
            println!("HUSH-CONVERT");
            let ffmpeg = PathBuf::from(value("--ffmpeg-location").unwrap()).join("ffmpeg.exe");
            let run = |input: &str, output: &str| {
                let status = Command::new(&ffmpeg)
                    .args(["-v", "error", "-f", "lavfi", "-i", input])
                    .args(["-t", "3", "-frames:v", "1"])
                    .arg(work.join(output))
                    .status();
                assert!(status.unwrap().success());
            };
            run("color=blue:size=320x180", "audio.jpg");
            let status = Command::new(&ffmpeg)
                .args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=3"])
                .args(["-b:a", "192k"])
                .arg(work.join("audio.mp3"))
                .status();
            assert!(status.unwrap().success());
        }
        "failure" => {
            // Invalid UTF-8 must not stop Hush from reading the output.
            use std::io::Write;
            std::io::stderr().write_all(b"WARNING: \xff\xfe\n").unwrap();
            eprintln!(
                "ERROR: [youtube] {id}: Private video. Sign in if you've been granted access"
            );
            exit(1);
        }
        "nofile0" => {}
        "badfile" => {
            meta(id, "Bad file");
            std::fs::write(work.join("audio.mp3"), "not audio").unwrap();
        }
        "wrongid" => {
            meta("another0001", "Wrong video");
            std::fs::write(work.join("audio.mp3"), "not audio").unwrap();
        }
        "hang000" => {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .arg("child")
                .spawn()
                .unwrap();
            meta(id, &child.id().to_string());
            child.wait().unwrap();
        }
        _ => panic!("unexpected video ID: {id}"),
    }
}
