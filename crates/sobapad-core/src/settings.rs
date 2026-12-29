//! ユーザー設定(`<app_data>/settings.json`)。欠けた項目は既定値で補い、範囲外は丸める。

/// ウィンドウの不透明度の下限(%)。見えなくなって操作できなくなるのを防ぐ
pub const MIN_OPACITY_PERCENT: u8 = 20;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::file::{FileError, LineEnding, atomic_write};

const FILE: &str = "settings.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub version: u32,
    /// 欧文・メインの等幅フォント
    pub font_family: String,
    /// 日本語(全角)のフォールバック。半角の 2 倍幅になるものが望ましい
    pub fallback_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub ligatures: bool,
    /// 配色テーマ ID。"auto" は OS のライト/ダークに追従
    pub theme: String,
    /// 折り返し: "off"(しない) / "window"(ウィンドウ幅) / "column"(指定桁)
    pub wrap_mode: String,
    /// 指定桁での折り返し・桁ガイドの桁数(全角は 2 桁)
    pub column: u32,
    /// 桁ガイド(縦線)を表示するか
    pub ruler: bool,
    /// ミニマップ(右端の縮小プレビュー)を表示するか
    pub minimap: bool,
    /// 差分比較パネルの既定表示位置("bottom" / "right" / "popup")
    pub compare_layout: String,
    /// タブ幅(1〜16、既定 4)
    pub tab_size: u8,
    /// Tab キーでスペースを挿入するか(false ならタブ文字)
    pub insert_spaces: bool,
    /// ファイルを開いたとき内容からインデント設定を自動判定するか
    pub auto_indent_detect: bool,
    /// 入力補完のポップアップ: "auto"(コード言語のみ) / "on" / "off"
    pub complete_mode: String,
    /// 括弧・引用符の自動補完: "auto"(コード言語のみ) / "on" / "off"
    pub brackets_mode: String,
    /// 新規ファイルのエンコーディング(encoding_rs の名前。例: "UTF-8", "Shift_JIS")
    pub new_encoding: String,
    /// 新規ファイルに BOM を付けるか
    pub new_bom: bool,
    /// 新規ファイルの改行コード
    pub new_line_ending: LineEnding,
    /// 常に他のウィンドウの手前に表示するか
    pub always_on_top: bool,
    /// 起動済みなら、新しいウィンドウを作らず既存のウィンドウのタブで開く
    pub single_instance: bool,
    /// ファイル名のない新規文書の言語を、内容から自動で判定する
    pub auto_language: bool,
    /// ウィンドウの不透明度(%)。20〜100
    pub opacity: u8,
    /// 保存のたびに旧い版を履歴に残すか(機密のファイルを扱うときはオフにできる)
    pub history_enabled: bool,
    /// 保存履歴: 1 ファイルあたりに残す世代数
    pub history_versions: u32,
    /// 保存履歴: 1 ファイルあたりの合計サイズ上限(MB)
    pub history_per_file_mb: u32,
    /// 保存履歴: 履歴全体の合計サイズ上限(MB)
    pub history_total_mb: u32,
    /// キーボードショートカットの上書き(コマンド ID → キー。例: "file.save": "Ctrl+Shift+S")。
    /// 空文字は「割り当てなし」。書かれていないコマンドは初期値のまま
    pub shortcuts: std::collections::BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            font_family: "Cascadia Code".into(),
            fallback_family: "BIZ UDGothic".into(),
            font_size: 14.0,
            line_height: 1.5,
            ligatures: true,
            theme: "auto".into(),
            wrap_mode: "off".into(),
            column: 80,
            ruler: false,
            minimap: false,
            compare_layout: "bottom".into(),
            tab_size: 4,
            insert_spaces: true,
            auto_indent_detect: true,
            complete_mode: "auto".into(),
            brackets_mode: "auto".into(),
            new_encoding: "UTF-8".into(),
            new_bom: false,
            new_line_ending: LineEnding::Crlf,
            always_on_top: false,
            single_instance: true,
            auto_language: true,
            opacity: 100,
            history_enabled: true,
            history_versions: 30,
            history_per_file_mb: 200,
            history_total_mb: 2048,
            shortcuts: std::collections::BTreeMap::new(),
        }
    }
}

impl Settings {
    fn sanitized(mut self) -> Self {
        let d = Settings::default();
        // NaN も既定値に戻す
        self.font_size = if self.font_size.is_finite() {
            self.font_size.clamp(8.0, 48.0)
        } else {
            d.font_size
        };
        self.line_height = if self.line_height.is_finite() {
            self.line_height.clamp(1.0, 3.0)
        } else {
            d.line_height
        };
        // CSS の font-family に埋め込むため引用符・制御文字を除く
        for s in [&mut self.font_family, &mut self.fallback_family] {
            s.retain(|c| {
                !c.is_control() && c != '"' && c != '\\' && c != ';' && c != '{' && c != '}'
            });
            *s = s.chars().take(100).collect();
        }
        if !matches!(self.wrap_mode.as_str(), "off" | "window" | "column") {
            self.wrap_mode = d.wrap_mode;
        }
        if !matches!(self.compare_layout.as_str(), "bottom" | "right" | "popup") {
            self.compare_layout = d.compare_layout;
        }
        self.column = self.column.clamp(20, 400);
        self.tab_size = self.tab_size.clamp(1, 16);
        // ショートカット: ID は英数字と . _ - のみ(64 文字まで)、キーは 40 文字まで、全体で 300 件まで
        self.shortcuts = std::mem::take(&mut self.shortcuts)
            .into_iter()
            .filter(|(id, key)| {
                !id.is_empty()
                    && id.chars().count() <= 64
                    && id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                    && key.chars().count() <= 40
                    && !key.chars().any(char::is_control)
            })
            .take(300)
            .collect();
        // 履歴の上限: 極端な値でディスクを使い切ったり、履歴が機能しなくなったりしないよう範囲を設ける
        self.history_versions = self.history_versions.clamp(1, 500);
        self.history_per_file_mb = self.history_per_file_mb.clamp(10, 10_000);
        self.history_total_mb = self
            .history_total_mb
            .clamp(100, 100_000)
            .max(self.history_per_file_mb);
        // 透明にしすぎると画面が見えず操作できなくなるので、下限を設ける
        self.opacity = self.opacity.clamp(MIN_OPACITY_PERCENT, 100);
        for m in [&mut self.complete_mode, &mut self.brackets_mode] {
            if !matches!(m.as_str(), "auto" | "on" | "off") {
                *m = "auto".into();
            }
        }
        // 新規ファイルのエンコーディングは、知っている名前だけを正式名に直して使う(不明なら UTF-8)
        self.new_encoding = crate::file::encoding_for_label(self.new_encoding.trim())
            .map_or_else(|| d.new_encoding.clone(), |e| e.name().to_string());
        // テーマ ID は英数字・ハイフン・アンダースコアのみ(ファイル名由来)
        self.theme
            .retain(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
        self.theme = self.theme.chars().take(64).collect();
        if self.theme.is_empty() {
            self.theme = d.theme;
        }
        self
    }
}

pub fn read_settings(dir: &Path) -> Settings {
    fs::read(dir.join(FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(crate::file::strip_bom(&b)).ok())
        .unwrap_or_default()
        .sanitized()
}

/// 壊れた settings.json の退避先
const BROKEN_FILE: &str = "settings.broken.json";

pub fn write_settings(dir: &Path, s: &Settings) -> Result<(), FileError> {
    fs::create_dir_all(dir)?;
    // 手編集で構文を壊したファイルを、既定値で黙って上書きして失わないよう、先に退避しておく
    if let Ok(old) = fs::read(dir.join(FILE))
        && serde_json::from_slice::<Settings>(crate::file::strip_bom(&old)).is_err()
    {
        let _ = fs::write(dir.join(BROKEN_FILE), old);
    }
    let json = serde_json::to_vec_pretty(&s.clone().sanitized())
        .map_err(|e| FileError::Io(std::io::Error::other(e)))?;
    atomic_write(&dir.join(FILE), &json)?;
    Ok(())
}

/// アプリから設定を読む(保存のたびに履歴の上限を知るために使う。小さなファイルなので毎回読んでよい)
pub fn load(app: &crate::compat::App) -> Settings {
    dir(app).map(|d| read_settings(&d)).unwrap_or_default()
}

/// settings.json の場所(「設定ファイルを開く」用)
pub fn settings_file_path(app: crate::compat::App) -> Result<String, FileError> {
    Ok(dir(&app)?.join(FILE).to_string_lossy().into_owned())
}

fn dir(app: &crate::compat::App) -> Result<PathBuf, FileError> {
    crate::compat::app_data_dir(app).map_err(|e| FileError::Io(std::io::Error::other(e)))
}

pub fn load_settings(app: crate::compat::App) -> Result<Settings, FileError> {
    Ok(read_settings(&dir(&app)?))
}

pub fn save_settings(app: crate::compat::App, settings: Settings) -> Result<(), FileError> {
    write_settings(&dir(&app)?, &settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_corrupt_gives_defaults() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_settings(d.path()), Settings::default());
        fs::write(d.path().join(FILE), b"{oops").unwrap();
        assert_eq!(read_settings(d.path()), Settings::default());
    }

    #[test]
    fn partial_json_fills_defaults() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(FILE), br#"{"fontSize": 18}"#).unwrap();
        let s = read_settings(d.path());
        assert_eq!(s.font_size, 18.0);
        assert_eq!(s.font_family, "Cascadia Code");
    }

    #[test]
    fn wrap_settings_are_validated() {
        let s = Settings {
            wrap_mode: "evil".into(),
            column: 9999,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!((s.wrap_mode.as_str(), s.column), ("off", 400));
        let s = Settings {
            wrap_mode: "column".into(),
            column: 3,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!((s.wrap_mode.as_str(), s.column), ("column", 20));
        // 既存の settings.json(新項目なし)は既定値で補われる
        let d = Settings::default();
        assert_eq!(
            (d.wrap_mode.as_str(), d.column, d.ruler),
            ("off", 80, false)
        );
    }

    #[test]
    fn new_file_defaults_are_validated() {
        let d = Settings::default();
        assert_eq!(
            (d.new_encoding.as_str(), d.new_bom, d.new_line_ending),
            ("UTF-8", false, LineEnding::Crlf)
        );
        // ラベルは正式名に直る。知らない名前は UTF-8 に戻る
        let s = Settings {
            new_encoding: " shift_jis ".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.new_encoding, "Shift_JIS");
        let s = Settings {
            new_encoding: "no-such".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.new_encoding, "UTF-8");
    }

    #[test]
    fn new_file_defaults_roundtrip_and_old_files_get_defaults() {
        let d = tempfile::tempdir().unwrap();
        // 新項目のない古い settings.json は既定値で補われる
        fs::write(d.path().join(FILE), br#"{"fontSize": 16}"#).unwrap();
        let s = read_settings(d.path());
        assert_eq!(
            (s.new_encoding.as_str(), s.new_line_ending),
            ("UTF-8", LineEnding::Crlf)
        );
        // 保存して読み直しても保たれる(改行は "Lf" などの文字列)
        let s = Settings {
            new_encoding: "Shift_JIS".into(),
            new_bom: true,
            new_line_ending: LineEnding::Lf,
            ..Settings::default()
        };
        write_settings(d.path(), &s).unwrap();
        let r = read_settings(d.path());
        assert_eq!(
            (r.new_encoding.as_str(), r.new_bom, r.new_line_ending),
            ("Shift_JIS", true, LineEnding::Lf)
        );
    }

    #[test]
    fn settings_json_saved_with_a_bom_is_still_read() {
        // Windows のメモ帳などで保存すると UTF-8 BOM が付く。それでも設定を失わない
        let d = tempfile::tempdir().unwrap();
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(br#"{"fontSize": 21, "opacity": 60}"#);
        fs::write(d.path().join(FILE), b).unwrap();
        let s = read_settings(d.path());
        assert_eq!((s.font_size, s.opacity), (21.0, 60));
    }

    #[test]
    fn shortcuts_are_filtered_and_roundtrip() {
        let mut m = std::collections::BTreeMap::new();
        m.insert("file.save".to_string(), "Ctrl+Shift+S".to_string());
        m.insert("view.wrap".to_string(), String::new()); // 割り当てなし
        m.insert("bad id!".to_string(), "Ctrl+X".to_string());
        m.insert("ok".to_string(), "x".repeat(41));
        let s = Settings {
            shortcuts: m,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.shortcuts.len(), 2);
        assert_eq!(s.shortcuts["file.save"], "Ctrl+Shift+S");
        assert_eq!(s.shortcuts["view.wrap"], "");
        let d = tempfile::tempdir().unwrap();
        write_settings(d.path(), &s).unwrap();
        assert_eq!(read_settings(d.path()).shortcuts, s.shortcuts);
        // 書かれていなければ空(=すべて初期値)
        fs::write(d.path().join(FILE), br#"{"fontSize": 15}"#).unwrap();
        assert!(read_settings(d.path()).shortcuts.is_empty());
    }

    #[test]
    fn history_limits_are_clamped_and_consistent() {
        let s = Settings {
            history_versions: 0,
            history_per_file_mb: 1,
            history_total_mb: 5,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(
            (
                s.history_versions,
                s.history_per_file_mb,
                s.history_total_mb
            ),
            (1, 10, 100)
        );
        // 全体の上限が 1 ファイルの上限より小さくならない
        let s = Settings {
            history_per_file_mb: 5000,
            history_total_mb: 200,
            ..Settings::default()
        }
        .sanitized();
        assert!(s.history_total_mb >= s.history_per_file_mb);
        let d = Settings::default();
        assert_eq!(
            (
                d.history_versions,
                d.history_per_file_mb,
                d.history_total_mb
            ),
            (30, 200, 2048)
        );
    }

    #[test]
    fn a_broken_settings_file_is_kept_aside_before_being_overwritten() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(FILE), b"{ \"fontSize\": 20, oops").unwrap();
        // 壊れているので既定値で読まれる
        assert_eq!(read_settings(d.path()), Settings::default());
        write_settings(d.path(), &Settings::default()).unwrap();
        // 上書きされたが、手編集の内容は退避先に残っている
        assert_eq!(
            fs::read(d.path().join(BROKEN_FILE)).unwrap(),
            b"{ \"fontSize\": 20, oops"
        );
        assert!(
            serde_json::from_slice::<Settings>(&fs::read(d.path().join(FILE)).unwrap()).is_ok()
        );
    }

    #[test]
    fn a_valid_settings_file_is_not_copied_to_the_broken_file() {
        let d = tempfile::tempdir().unwrap();
        write_settings(d.path(), &Settings::default()).unwrap();
        write_settings(d.path(), &Settings::default()).unwrap();
        assert!(!d.path().join(BROKEN_FILE).exists());
    }

    #[test]
    fn opacity_is_clamped_and_old_files_get_defaults() {
        let s = Settings {
            opacity: 3,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.opacity, 20);
        let s = Settings {
            opacity: 200,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.opacity, 100);
        let d = Settings::default();
        assert_eq!((d.always_on_top, d.opacity), (false, 100));
    }

    #[test]
    fn assist_modes_are_validated() {
        let s = Settings {
            complete_mode: "x".into(),
            brackets_mode: "off".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(
            (s.complete_mode.as_str(), s.brackets_mode.as_str()),
            ("auto", "off")
        );
        let d = Settings::default();
        assert_eq!(
            (d.complete_mode.as_str(), d.brackets_mode.as_str()),
            ("auto", "auto")
        );
    }

    #[test]
    fn theme_id_is_sanitized() {
        let s = Settings {
            theme: "../あ\"x".repeat(40),
            ..Settings::default()
        }
        .sanitized();
        assert!(s.theme.chars().count() <= 64);
        assert!(!s.theme.contains(['/', '.', '"']));
        let e = Settings {
            theme: "///".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(e.theme, "auto");
    }

    #[test]
    fn long_multibyte_name_does_not_panic() {
        let s = Settings {
            font_family: "游".repeat(150),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.font_family.chars().count(), 100);
    }

    #[test]
    fn out_of_range_and_css_injection_are_sanitized() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings {
            font_size: 500.0,
            line_height: 0.1,
            font_family: "A\"; } body { display:none".into(),
            ..Settings::default()
        };
        write_settings(d.path(), &s).unwrap();
        let r = read_settings(d.path());
        assert_eq!((r.font_size, r.line_height), (48.0, 1.0));
        assert!(!r.font_family.contains(['"', ';', '{', '}']));
    }
}
