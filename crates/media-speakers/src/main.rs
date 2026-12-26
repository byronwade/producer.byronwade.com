fn main() {
    media_speakers::os::stop_children_with_this_process();
    media_core::cli(media_speakers::JOBS)
}
