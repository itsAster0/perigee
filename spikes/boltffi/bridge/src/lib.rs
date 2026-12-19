//! The app's own cdylib. It links the facade, adds one extension and exports the constructor.
//! The export macros expand to `::boltffi::…`; this alias points that path at the facade.
extern crate facade as boltffi;

// Keeps the app's unrelated exports linked into the same library.
pub use appffi;

facade::scaffolding!();

use facade::{BatchSink, Engine, EngineConfig, EngineError, Extension, TextPort, export};
use std::sync::Arc;

struct CampusExtension;
impl Extension for CampusExtension {
    fn name(&self) -> String {
        "campus".into()
    }
}

#[export]
pub fn create_engine(
    config: EngineConfig,
    measurer: Arc<dyn TextPort>,
    sink: Arc<dyn BatchSink>,
) -> Result<Engine, EngineError> {
    Engine::with_extensions(config, measurer, sink, vec![Box::new(CampusExtension)])
}
