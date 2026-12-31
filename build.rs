use std::process::Command;

fn main() {
    for input in [
        "src",
        "index.html",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "vite.config.js",
    ] {
        println!("cargo:rerun-if-changed=ui/{input}");
    }
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let run = |args: &[&str]| {
        assert!(
            Command::new(npm)
                .current_dir("ui")
                .args(args)
                .status()
                .expect("Install Node.js and npm to build the viewer")
                .success(),
            "UI build failed. Run npm ci in ui/ and check the build output."
        );
    };
    if !std::path::Path::new("ui/node_modules/vite").exists() {
        run(&["ci", "--no-audit", "--no-fund"]);
    }
    run(&["run", "build"]);
}
