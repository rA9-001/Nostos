#[path = "../../tools/windows_resource.rs"]
mod windows_resource;

fn main() {
    windows_resource::embed("Nostos.Service", "", None);
}
