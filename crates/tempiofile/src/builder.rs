use std::path::PathBuf;

pub struct TempFileBuilder {
    dir: Option<PathBuf>,
    prefix: Option<String>,
    suffix: Option<String>,
}

impl TempFileBuilder {
    pub fn new() -> Self {
        todo!()
    }
}
