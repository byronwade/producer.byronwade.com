fn main() {
    media_check::renderer::stop_children_with_this_process();
    media_core::cli(media_check::JOBS)
}
