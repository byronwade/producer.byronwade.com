fn main() {
    if std::env::args().nth(1).is_some_and(|a| a == "--help") {
        return print!("{}", include_str!("help.txt"));
    }
    media_core::cli(media_steady::JOBS)
}
