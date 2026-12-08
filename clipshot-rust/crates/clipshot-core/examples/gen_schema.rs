//! Prints the settings schema template; used by `make schema`.

fn main() {
    print!("{}", clipshot_core::settings::schema_template());
}
