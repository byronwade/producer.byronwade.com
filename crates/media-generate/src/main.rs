fn main() {
    let stories = media_generate::Stories::new();
    media_generate::serve(|action, args| stories.call(media_generate::Caller::Program, action, args));
}
