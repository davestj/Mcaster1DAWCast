fn main() {
    dawcast_host::host_if_asked();
    // For the tests: what is found in the folders of this environment.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [what, memory] = &args[..]
        && what == "list"
    {
        dawcast_host::list(Some(memory.as_ref())).iter().for_each(|f| println!("{}\t{}\t{}\t{}", f.maker, f.name, f.instrument, f.id));
    }
    eprintln!("started by Mcaster1DAWCast to run a plugin");
}
