use boardcraft_plugin::{Plugin, Uuid};

fn summarize(plugin: &Plugin, board: Uuid) -> Result<(), boardcraft_plugin::Error> {
    let jobs = plugin.titles(board)?.titles;
    println!("{} jobs", jobs.len());
    for title in jobs.iter().take(5) {
        println!("  {title:?}");
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let origin = args.next().ok_or("expected server origin")?;
    let board = args.next().ok_or("expected board UUID")?.parse()?;
    let token =
        std::env::var("BOARDCRAFT_PLUGIN_TOKEN").map_err(|_| "set BOARDCRAFT_PLUGIN_TOKEN")?;
    let plugin = Plugin::new(&origin, &token)?;
    // Subscribe first so a rename during the initial read still triggers a refresh.
    let mut events = plugin.watch_titles(board)?;
    summarize(&plugin, board)?;
    loop {
        let event = events.next_event()?;
        summarize(&plugin, event.board_id)?;
    }
}
