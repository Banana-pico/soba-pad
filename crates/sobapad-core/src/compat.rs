use std::path::PathBuf;

/// アプリのデータ置き場を保持する
#[derive(Clone, Debug)]
pub struct App {
    pub data_dir: PathBuf,
}
pub type Bin = Vec<u8>;
pub fn bin(v: Vec<u8>) -> Bin {
    v
}
pub fn app_data_dir(app: &App) -> Result<PathBuf, std::io::Error> {
    Ok(app.data_dir.clone())
}
