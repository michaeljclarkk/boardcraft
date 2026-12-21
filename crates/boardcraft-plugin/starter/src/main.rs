use boardcraft_plugin::Plugin;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let origin = args.next().ok_or("expected server origin")?;
    let board = args.next().ok_or("expected board UUID")?.parse()?;
    let token =
        std::env::var("BOARDCRAFT_PLUGIN_TOKEN").map_err(|_| "set BOARDCRAFT_PLUGIN_TOKEN")?;
    let plugin = Plugin::new(&origin, &token)?;
    println!("{} titles", plugin.titles(board)?.titles.len());
    Ok(())
}
