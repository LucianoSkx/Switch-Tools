fn main() {
    // Headless backend for the Flutter frontend: JSON lines on stdin/stdout.
    sak_linux::bridge::serve();
}
