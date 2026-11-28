//! The set of described components the window chrome declares, generated from where each is declared
//! (`tilo-component-scan`): a component is in it because its source says `impl Described`, never
//! because a list names it.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tilo_component_scan::build(
        std::path::Path::new("src"),
        tilo_component_scan::Exports::TopModules,
    )
}
