fn main() {
    if std::env::args().nth(1).is_some_and(|a| a == "--help") {
        return print!("{}", include_str!("help.txt"));
    }
    media_reframe::os::stop_children_with_this_process();
    media_core::cli(media_reframe::JOBS)
}
