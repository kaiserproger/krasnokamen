//! The SDK hello component in its existing timer and /hello modes. Shared by
//! the controlled core schedule and the independent real TCP consumer.

use std::path::Path;

// Eight due callbacks per instance. 64 broadcasts leave room for 15 recipients
// under the stock 1024-entry seal (one trace per broadcast), within the edge's
// default 20-player limit. Neither the host nor the world gets a smaller queue.
pub const SENDERS: usize = 8;
pub const TIMERS: usize = 8;
pub const BROADCASTS: usize = SENDERS * TIMERS;
pub const AT_LIMIT: usize = mc_script::MAX_SCRIPT_EVENT_QUEUE_CAPACITY / BROADCASTS - 1;
pub const REPLY: &str = "Hello from a WASM plugin.";
pub const BACKLOG: &str = "plugin callback backlog overflow: world halted (fail closed)";

pub fn package(root: &Path, bytes: &[u8], id: &str, declarations: &str, config: &str) {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.toml"),
        format!("id={id:?}\nname={id:?}\nversion='0.1.0'\napi='0.9.0'\n{declarations}\n"),
    )
    .unwrap();
    std::fs::write(dir.join("plugin.wasm"), bytes).unwrap();
    std::fs::write(dir.join("config.toml"), config).unwrap();
}

pub fn neighbor(root: &Path, bytes: &[u8]) {
    package(
        root,
        bytes,
        "neighbor",
        "player_commands=['hello']\ncommand_permissions={hello='test.use'}\nhooks=['before-build']",
        "",
    );
}

pub fn broadcasters(root: &Path, bytes: &[u8]) {
    for i in 0..SENDERS {
        package(
            root,
            bytes,
            &format!("sender-{i}"),
            "events=['player.joined']",
            &format!("mode='timers'\nscript='fanout'\ncount={TIMERS}\n"),
        );
    }
}
