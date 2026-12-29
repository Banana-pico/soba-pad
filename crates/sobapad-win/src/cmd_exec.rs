//! メニュー・ショートカット・コマンドパレット共通のコマンド実行ディスパッチ(`App::exec`)。

use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use crate::app::App;
use crate::dialogs;
use crate::doc::Doc;
use crate::menu::{Cmd, describe_meta};
use crate::syntax::Lang;
use crate::textconv;

impl App {
    /// メニュー・ショートカット共通のコマンド実行
    pub fn exec(&mut self, c: Cmd) {
        let mutates_text = matches!(
            c,
            Cmd::Undo
                | Cmd::Redo
                | Cmd::Cut
                | Cmd::Paste
                | Cmd::DupDown
                | Cmd::DupUp
                | Cmd::DelLine
                | Cmd::MoveUp
                | Cmd::MoveDown
                | Cmd::Join
                | Cmd::SortAsc
                | Cmd::SortDesc
                | Cmd::Reverse
                | Cmd::Unique
                | Cmd::RemoveBlank
                | Cmd::TrimTrailing
                | Cmd::Upper
                | Cmd::Lower
                | Cmd::Conv(_)
                | Cmd::Comment
                | Cmd::IndentMore
                | Cmd::IndentLess
        );
        if mutates_text && self.reject_if_readonly() {
            return;
        }
        if mutates_text {
            self.keymacro.record(crate::keymacro::MacroStep::Cmd(c));
        }
        match c {
            Cmd::New => self.new_tab(),
            Cmd::Open => self.open_dialog(),
            Cmd::Save => {
                self.save(false);
            }
            Cmd::SaveAs => {
                self.save(true);
            }
            Cmd::CloseTab => {
                self.close_tab(self.active);
            }
            Cmd::ReopenClosed => self.reopen_closed_tab(None),
            Cmd::ReopenClosedAt(i) => self.reopen_closed_tab(Some(i as usize)),
            Cmd::QuickOpen => self.open_quick_open(),
            Cmd::GotoLine => self.open_goto_line(),
            Cmd::ZoomIn => self.zoom_by(1.0),
            Cmd::ZoomOut => self.zoom_by(-1.0),
            Cmd::ZoomReset => self.zoom_reset(),
            // 確認付きの終了処理(WM_CLOSE)へ回す
            Cmd::Quit => unsafe {
                let _ = PostMessageW(
                    Some(self.hwnd),
                    WM_CLOSE,
                    Default::default(),
                    Default::default(),
                );
            },
            Cmd::Undo => {
                self.doc_mut().do_undo();
            }
            Cmd::Redo => {
                self.doc_mut().do_redo();
            }
            Cmd::Cut => self.cut(),
            Cmd::Copy => {
                if self.csv_active() {
                    self.csv_copy_cell();
                } else {
                    self.copy();
                }
            }
            Cmd::Paste => self.paste(),
            Cmd::SelectAll => self.doc_mut().select_all(),
            Cmd::ToggleTheme => self.toggle_theme_panel(),
            Cmd::ReopenAs(enc) => self.reopen_as(enc),
            Cmd::SaveEncoding(enc) => self.doc_mut().set_encoding(enc),
            Cmd::ToggleBom => self.doc_mut().toggle_bom(),
            Cmd::SetEol(e) => self.doc_mut().set_line_ending(e),
            Cmd::FindOpen => self.open_find(false),
            Cmd::FindReplace => self.open_find(true),
            Cmd::FindNext => self.find_or_open(true),
            Cmd::FindPrev => self.find_or_open(false),
            Cmd::BookmarkToggle => self.toggle_bookmark(),
            Cmd::BookmarkNext => self.jump_bookmark(true),
            Cmd::BookmarkPrev => self.jump_bookmark(false),
            Cmd::BookmarkClear => self.clear_bookmarks(),
            Cmd::BookmarkMatches => self.bookmark_search_matches(),
            Cmd::BookmarkExtract => self.extract_bookmarked_to_tab(),
            Cmd::BookmarkDelete => self.delete_bookmarked_lines(true),
            Cmd::BookmarkDeleteUnmarked => self.delete_bookmarked_lines(false),
            Cmd::FormatJson => self.run_format(crate::format::FormatKind::JsonPretty),
            Cmd::MinifyJson => self.run_format(crate::format::FormatKind::JsonMinify),
            Cmd::FormatXml => self.run_format(crate::format::FormatKind::XmlPretty),
            Cmd::MinifyXml => self.run_format(crate::format::FormatKind::XmlMinify),
            Cmd::MacroToggleRecord => self.macro_toggle_record(),
            Cmd::MacroPlay => self.macro_play(1),
            Cmd::MacroPlayToEnd => self.macro_play_to_end(),
            Cmd::OpenLinkAtCaret => self.open_link_at_caret(),
            Cmd::Print => self.print_current_doc(),
            Cmd::Fold => self.doc_mut().fold_caret(),
            Cmd::Unfold => self.doc_mut().unfold_caret(),
            Cmd::FoldAll => self.doc_mut().fold_all(),
            Cmd::UnfoldAll => self.doc_mut().unfold_all(),
            Cmd::SetLang(i) => {
                let lang = Lang::MENU.get(i as usize).copied();
                self.doc_mut().set_language(lang);
            }
            Cmd::SetUserLang(i) => {
                if let Some(ul) = crate::user_lang::list().get(i as usize).cloned() {
                    self.doc_mut().set_user_language(ul);
                }
            }
            Cmd::OpenUserLangDir => self.open_user_lang_dir(),
            Cmd::ReloadUserLangs => self.reload_user_langs(true),
            Cmd::SelectNext => self.doc_mut().select_next_occurrence(),
            Cmd::SelectMatches => self.doc_mut().select_all_occurrences(),
            Cmd::CursorAbove => self.doc_mut().add_cursors_vertical(true),
            Cmd::CursorBelow => self.doc_mut().add_cursors_vertical(false),
            Cmd::ToggleOutline => self.toggle_outline(),
            Cmd::OutlineJump => self.outline_jump_open(),
            Cmd::DupDown => self.doc_mut().duplicate_lines(true),
            Cmd::DupUp => self.doc_mut().duplicate_lines(false),
            Cmd::DelLine => self.doc_mut().delete_lines(),
            Cmd::MoveUp => self.doc_mut().move_lines(true),
            Cmd::MoveDown => self.doc_mut().move_lines(false),
            Cmd::Join => self.doc_mut().join_lines(),
            Cmd::SortAsc => self.doc_mut().transform_lines(textconv::sort_asc),
            Cmd::SortDesc => self.doc_mut().transform_lines(textconv::sort_desc),
            Cmd::Reverse => self.doc_mut().transform_lines(textconv::reverse),
            Cmd::Unique => self.doc_mut().transform_lines(textconv::unique),
            Cmd::RemoveBlank => self.doc_mut().transform_lines(textconv::remove_blank),
            Cmd::TrimTrailing => self.doc_mut().transform_lines(textconv::trim_trailing),
            Cmd::Upper => self.doc_mut().map_selection(|s| s.to_uppercase()),
            Cmd::Lower => self.doc_mut().map_selection(|s| s.to_lowercase()),
            Cmd::Conv(i) => {
                if let Some((_, f)) = textconv::CONVERSIONS.get(i as usize) {
                    self.doc_mut().convert_selection(*f);
                }
            }
            Cmd::Comment => self.doc_mut().toggle_comment(),
            Cmd::IndentMore => self.doc_mut().indent(true),
            Cmd::IndentLess => self.doc_mut().indent(false),
            Cmd::Palette => self.open_palette(),
            Cmd::OpenRecent(i) => {
                if let Some(p) = self.recent.get(i as usize).cloned() {
                    self.open_path(std::path::Path::new(&p));
                }
            }
            Cmd::ClearRecent => self.clear_recent(),
            Cmd::ToggleSidebar => self.toggle_sidebar(),
            Cmd::ToggleMarks => self.show_marks = !self.show_marks,
            Cmd::SetOpt(r, o) => self.settings_pick(r, o),
            Cmd::OpenSettings => self.open_settings(),
            Cmd::OpenSettingsFile => {
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
                let path = self.data_dir.join("settings.json");
                self.close_settings();
                self.open_path(&path);
            }
            Cmd::History => self.open_history(),
            Cmd::ClearHistory => {
                if crate::dialogs::confirm(
                    self.hwnd,
                    "保存履歴をすべて削除します(元に戻せません)。よろしいですか?",
                ) {
                    let dir = self.data_dir.join("history");
                    match std::fs::remove_dir_all(&dir) {
                        Ok(()) => self.flash("保存履歴を削除しました"),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            self.flash("削除する履歴はありません")
                        }
                        Err(e) => self.flash(&format!("削除できませんでした: {e}")),
                    }
                }
            }
            Cmd::FindInFiles => self.open_fif(),
            Cmd::FindInTabs => self.open_fif_tabs(),
            Cmd::FindInCurrent => self.open_fif_current(),
            Cmd::Noop => {}
            Cmd::ToggleTop => self.set_look(Some(!self.settings.always_on_top), None),
            Cmd::SetOpacity(p) => self.set_look(None, Some(p)),
            Cmd::SetWrap(m) => self.set_wrap(m, None),
            Cmd::SetColumn(c) => {
                let mode = self.settings.wrap_mode.clone();
                self.set_wrap(&mode, Some(c));
            }
            Cmd::Status(h) => {
                let x = self.status_more_x;
                self.status_action(h, x)
            }
            Cmd::SetComplete(m) => {
                self.settings.complete_mode = m.to_string();
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
                self.assist = None;
            }
            Cmd::SetBrackets(m) => {
                self.settings.brackets_mode = m.to_string();
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
            }
            Cmd::SetNewDefault => {
                let m = self.doc().meta.clone();
                self.settings.new_encoding = m.encoding.clone();
                self.settings.new_bom = m.bom;
                self.settings.new_line_ending = m.line_ending;
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
                let text = format!(
                    "新規ファイルの既定を {} にしました",
                    describe_meta(&m.encoding, m.bom, m.line_ending)
                );
                self.flash(&text);
            }
            Cmd::CopyStat(i) => {
                if let Some(v) = self.stat_copy.get(i as usize).cloned() {
                    self.set_clipboard(&v);
                    self.flash(&format!("コピーしました: {v}"));
                }
            }
            Cmd::FontPanel => self.toggle_font_panel(),
            Cmd::ExplorerRegister | Cmd::ExplorerUnregister => {
                let on = matches!(c, Cmd::ExplorerRegister);
                let r = if on {
                    sobapad_core::explorer::explorer_register()
                } else {
                    sobapad_core::explorer::explorer_unregister()
                };
                let text = match r {
                    Ok(()) if on => {
                        "右クリックメニューに「SobaPad で開く」を登録しました".to_string()
                    }
                    Ok(()) => "右クリックメニューの登録を解除しました".to_string(),
                    Err(e) => format!("登録を変更できませんでした: {e}"),
                };
                crate::dialogs::info(self.hwnd, "エクスプローラー連携", &text);
            }
            Cmd::AssocRegister => {
                let text = match sobapad_core::explorer::association_register() {
                    Ok(()) => {
                        crate::winlook::notify_assoc_changed();
                        // Windows の「既定のアプリ」の SobaPad のページを開く
                        let _ = std::process::Command::new(sobapad_core::explorer::system_exe(
                            "explorer.exe",
                        ))
                        .arg("ms-settings:defaultapps?registeredAppUser=SobaPad")
                        .spawn();
                        "「既定のアプリ」の一覧に SobaPad を登録しました。\n開いた画面で、SobaPad で開きたい拡張子(.txt など)を選んでください。\n(Windows の仕様で、アプリから既定を変更することはできません)".to_string()
                    }
                    Err(e) => format!("登録できませんでした: {e}"),
                };
                crate::dialogs::info(self.hwnd, "既定のアプリ", &text);
            }
            Cmd::AssocUnregister => {
                let text = match sobapad_core::explorer::association_unregister() {
                    Ok(()) => {
                        crate::winlook::notify_assoc_changed();
                        "既定のアプリの登録を解除しました".to_string()
                    }
                    Err(e) => format!("解除できませんでした: {e}"),
                };
                crate::dialogs::info(self.hwnd, "既定のアプリ", &text);
            }
            Cmd::TabClose(_)
            | Cmd::TabCloseOthers(_)
            | Cmd::TabCloseRight(_)
            | Cmd::TabCopyPath(_)
            | Cmd::TabReveal(_)
            | Cmd::TabDetach(_)
            | Cmd::MdCopy
            | Cmd::MdSelectAll
            | Cmd::MdLinkOpen
            | Cmd::MdLinkCopy => self.ctx_exec(c),
            Cmd::TabGo(i) => self.switch(i as usize),
            Cmd::Shortcuts => self.open_shortcuts(),
            Cmd::MdView => self.toggle_md_view(),
            Cmd::CsvView => self.toggle_csv_view(),
            Cmd::ToggleTail => self.toggle_tail(),
            Cmd::SplitRight => self.set_split(crate::split::SplitMode::Right),
            Cmd::SplitBottom => self.set_split(crate::split::SplitMode::Bottom),
            Cmd::SplitClose => self.set_split(crate::split::SplitMode::Off),
            Cmd::SplitFocusToggle => self.split_toggle_focus(),
            Cmd::SplitSyncScroll => self.split_toggle_sync(),
            Cmd::CompareFile => self.compare_with_file(),
            Cmd::CompareTab(i) => self.compare_with_tab(i as usize),
            Cmd::SetTabSize(n) => {
                self.doc_mut().tab_size = n.clamp(1, 16);
                self.rows_cache.replace(Default::default());
            }
            Cmd::ToggleInsertSpaces => {
                let d = self.doc_mut();
                d.insert_spaces = !d.insert_spaces;
            }
            Cmd::ConvertIndentSpaces => {
                if !self.reject_if_readonly() {
                    self.doc_mut().convert_indent(true);
                    self.flash("インデントをスペースに変換しました");
                }
            }
            Cmd::ConvertIndentTabs => {
                if !self.reject_if_readonly() {
                    self.doc_mut().convert_indent(false);
                    self.flash("インデントをタブに変換しました");
                }
            }
            Cmd::About => crate::dialogs::info(
                self.hwnd,
                "SobaPad について",
                &format!(
                    "SobaPad {}\n\n既存のエディタでは手の届かない「痒い所」に手が届く、コンテンポラリなメモ帳。\nライセンス: GPLv3\n\nキーボードショートカットは、settings.json の shortcuts で変えられます。",
                    env!("CARGO_PKG_VERSION")
                ),
            ),
            Cmd::ToggleRuler => {
                self.settings.ruler = !self.settings.ruler;
                let _ = sobapad_core::settings::write_settings(&self.data_dir, &self.settings);
            }
            Cmd::ToggleMinimap => self.toggle_minimap(),
            Cmd::ExtFilter => self.open_ext_filter(),
            Cmd::ToggleWrap => {
                let m = if self.settings.wrap_mode == "off" {
                    "window"
                } else {
                    "off"
                };
                self.set_wrap(m, None);
            }
        }
        self.reveal();
    }

    /// 指定したエンコーディングでファイルを読み直す(未保存の変更があれば確認)
    fn reopen_as(&mut self, enc: &str) {
        self.reopen_as_str(enc);
    }

    pub(crate) fn reopen_as_str(&mut self, enc: &str) {
        let Some(path) = self.doc().path.clone() else {
            return;
        };
        if self.doc().dirty
            && !dialogs::confirm(self.hwnd, "未保存の変更は失われます。開き直しますか?")
        {
            return;
        }
        match Doc::open(&path, Some(enc)) {
            Ok(d) => {
                self.docs[self.active] = d;
                self.reveal();
            }
            Err(e) => dialogs::error(self.hwnd, &format!("開き直せませんでした: {e}")),
        }
    }
}
