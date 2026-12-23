//! Win32 dispatch for the editor's existing inspector.
use super::*;
use crate::narration::{Action, Mode, Sheet};
use crate::narration_view::{self as view, Decoration};
use crate::ui_model::{ControlVisual, EditorLayout};
use openscreen_app::narration_clips::pending_hold;
use std::sync::mpsc::{self, Receiver};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_SPACE;

#[derive(Default)]
pub(super) struct Input {
    surrogate: Option<u16>,
    check: Option<Instant>,
    pending: Option<Receiver<Result<()>>>,
    failed: std::collections::HashSet<PathBuf>,
    project_id: String,
    playhead_row: Option<usize>,
}

fn redraw(ctx: &mut EditorWindowCtx) {
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

pub(super) fn sync(ctx: &mut EditorWindowCtx, changed: bool) {
    if changed {
        ctx.narration_input.check = Some(Instant::now() + std::time::Duration::from_millis(220));
        // A detached occurrence gets a new asset ID even when its underlying
        // file stays the same. Refill the mixer on identity changes and undo.
        let changed_assets = ctx.audio.lock().is_ok_and(|mix| {
            mix.doc.assets != ctx.state.doc.assets
                || mix.doc.audio_tracks != ctx.state.doc.audio_tracks
        });
        sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
        if changed_assets {
            spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
        }
    }
    seek_timeline_lock_free(ctx, ctx.state.timeline_sec);
    redraw(ctx);
}

fn stop_playback(ctx: &mut EditorWindowCtx) {
    if ctx.state.playing {
        toggle_play_pause(ctx);
    }
}

/// The microphone shortcut: open the Transcript tab and record from there.
pub(super) fn record_at_playhead(ctx: &mut EditorWindowCtx) {
    if ctx.state.mode != EditorWorkspaceMode::Edit || ctx.state.doc.timeline.clips.is_empty() {
        return;
    }
    stop_playback(ctx);
    let at = ctx.state.timeline_sec;
    ctx.state.open_narration_at_playhead();
    // Record from the playhead itself, not from the nearest word.
    ctx.state.narration.blur();
    ctx.state.timeline_sec = at;
    ctx.last_user_inspector_scroll = None;
    sync(ctx, false);
    narration_mic::start(ctx);
}

pub(super) fn select_clip(ctx: &mut EditorWindowCtx, id: &str, edit: bool) {
    if !ctx.state.select_timeline_clip(id) {
        return;
    }
    if ctx.state.narration_panel() {
        stop_playback(ctx);
        ctx.last_user_inspector_scroll = None;
        if edit {
            let sheet = Sheet::new(&ctx.state.doc);
            let at = sheet.at_time(ctx.state.timeline_sec);
            ctx.state.narration_place(&sheet, at, false);
        }
        sync(ctx, false);
    }
    redraw(ctx);
}

pub(super) fn review_command(ctx: &mut EditorWindowCtx, cmd: crate::transcript_review::Command) {
    use crate::transcript_review::Command;
    match cmd {
        Command::Options => {
            let fr = ctx.state.locale.starts_with("fr");
            let restore = if fr { "Restaurer les originaux…" } else { "Restore originals…" };
            let voices = openscreen_core::narration::recording::added_voices(&ctx.state.doc, fr);
            let titles: Vec<_> = std::iter::once(restore)
                .chain(voices.iter().map(|(_, title)| title.as_str()))
                .map(windows::core::HSTRING::from)
                .collect();
            let entries: Vec<_> = titles.iter().map(|t| PCWSTR(t.as_ptr())).collect();
            match popup(ctx, &entries) as usize {
                0 => {}
                1 => review_command(ctx, Command::Restore),
                n => action(ctx, Action::RemoveVoice(voices[n - 2].0.clone())),
            }
            return;
        }
        Command::Apply => {
            narration_generate::start(ctx);
        }
        Command::Settings => {
            ctx.state.apply_panel_action(InspectorControlAction::OpenVoiceSettings);
            ctx.state.transcript_review.resume = true;
            refresh_voice_settings(ctx);
        }
        _ => {
            if let Err(err) = ctx.state.apply_review_command(cmd) {
                ctx.state.status_banner = Some(err.to_string());
            }
        }
    }
    let changed = matches!(cmd, Command::Apply | Command::ConfirmRestore);
    if changed {ctx.gpu.reset_compositor_session();}
    sync(ctx,changed);
}

fn available(ctx: &EditorWindowCtx) -> bool {
    ctx.state.narration_panel()
        && ctx.state.dialog == ActiveDialog::None
        && !ctx.state.floating_menu_open()
}

fn sheet_hit(controls: &[crate::ui_model::PanelControl], x: f32, y: f32) -> Option<usize> {
    let row = controls.iter().find(|c| {
        matches!(c.visual, ControlVisual::Narration(Decoration::Row { .. }))
            && c.rect.contains(x, y)
    })?;
    let ControlVisual::Narration(Decoration::Row { first, last, .. }) = row.visual else {
        return None;
    };
    let mut at = first;
    for c in controls {
        let Some(offset) = view::offset(c) else {
            continue;
        };
        if offset < first || offset > last {
            continue;
        }
        if x < c.rect.x {
            return Some(if x < c.rect.x - 2. { at } else { offset });
        }
        if x <= c.rect.x + c.rect.width {
            if let ControlVisual::Narration(Decoration::InlineGap(_, letters)) = c.visual {
                let part = (x - c.rect.x) / c.rect.width.max(1.);
                return Some(offset + (part * letters as f32).round() as usize);
            }
            return Some(crate::ui_model::hit_test_inline_char_in_segment(
                &c.label, c.rect, offset, x,
            ));
        }
        at = offset + c.label.chars().count();
    }
    Some(at)
}

/// One-based index of the chosen entry, zero when dismissed.
fn popup(ctx: &EditorWindowCtx, entries: &[PCWSTR]) -> i32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0; };
        for (i, title) in entries.iter().enumerate() {
            let _ = AppendMenuW(menu, MF_STRING, i + 1, *title);
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, pt.x,pt.y,0,ctx.editor_hwnd,None).0;
        let _ = DestroyMenu(menu);
        cmd
    }
}

pub(super) fn context_menu(ctx: &mut EditorWindowCtx, layout: &EditorLayout, x:f32, y:f32) -> bool {
    if ctx.narration_mic.is_some() {
        return true;
    }
    if !available(ctx) || !ctx.state.narration_tools_available()
        || !layout.inspector_body_rect.contains(x,y)
        || view::footer_y(&layout.inspector_controls).is_some_and(|top| y >= top) {
        return false;
    }
    let sheet = Sheet::new(&ctx.state.doc);
    let hit = sheet_hit(&layout.inspector_controls,x,y);
    let inserted = hit
        .and_then(|at| sheet.piece(at))
        .map(|p| &ctx.state.doc.timeline.clips[p.clip])
        .filter(|c| c.is_synth_speech())
        .map(|c| c.id.clone());
    let offset = hit.unwrap_or(sheet.text.len());
    let fr = ctx.state.locale.starts_with("fr");
    let mut entries = vec![if fr { w!("Insérer un clip") } else { w!("Insert clip") }];
    if inserted.is_some() {
        entries.push(if fr { w!("Supprimer le clip inséré") } else { w!("Delete inserted clip") });
    }
    match (popup(ctx, &entries), inserted) {
        (1, _) => {
            stop_playback(ctx);
            ctx.state.narration_place(&sheet,offset,false);
            action(ctx,Action::Mode(Mode::Insert));
        }
        (2, Some(id)) => {
            stop_playback(ctx);
            handle_ui_hit(ctx.editor_hwnd, ctx, UiControlHit::DeleteClip(id));
        }
        _ => {}
    }
    true
}

pub(super) fn click(
    ctx: &mut EditorWindowCtx,
    layout: &EditorLayout,
    x: f32,
    y: f32,
    double: bool,
) -> bool {
    if ctx.state.dialog == ActiveDialog::TranscriptReview {
        let hit = layout.dialog_body_rect.filter(|body| {
            body.contains(x, y) && !crate::transcript_review::over_menu(&layout.dialog_controls, x, y)
        });
        let Some(at) = hit.and_then(|_| sheet_hit(&layout.dialog_controls, x, y)) else {
            return false;
        };
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        ctx.state.transcript_review.select(at, shift);
        ctx.state.narration.dragging = true;
        unsafe {
            let _ = SetCapture(ctx.editor_hwnd);
        }
        redraw(ctx);
        return true;
    }
    if !available(ctx) {
        return false;
    }
    let inside = layout.inspector_body_rect.contains(x, y);
    let controls = &layout.inspector_controls;
    let in_footer = inside && view::footer_y(controls).is_some_and(|top| y >= top);
    let menu = view::menu(controls);
    if in_footer || (inside && menu.is_some_and(|c| c.rect.contains(x, y))) {
        if let Some(InspectorControlAction::TranscriptReview(cmd)) = controls
            .iter().rev().find(|c| c.rect.contains(x,y)).map(|c| &c.action)
        {
            review_command(ctx, *cmd);
            return true;
        }
        if let Some(InspectorControlAction::Narration(a)) = controls
            .iter()
            .rev()
            .find(|c| c.rect.contains(x, y))
            .map(|c| &c.action)
        {
            action(ctx, a.clone());
        }
        return true;
    }
    if ctx.narration_mic.is_some() {
        return true;
    }
    // The progress card (including Cancel) was handled above. A render
    // owns only the transcript body, never the rail, preview or timeline.
    if ctx.state.narration.generating() {
        return inside;
    }
    if !inside {
        let was_active = ctx.state.narration.focused;
        ctx.state.narration.blur();
        if was_active {
            redraw(ctx);
        }
        return false;
    }
    if let Some(InspectorControlAction::Narration(
        a @ Action::RestoreCut { .. },
    )) = controls
        .iter()
        .rev()
        .find(|c| c.rect.contains(x, y))
        .map(|c| &c.action)
    {
        if !double {
            action(ctx, a.clone());
        }
        return true;
    }
    if let Some(i) = sheet_hit(controls, x, y) {
        stop_playback(ctx);
        let s = Sheet::new(&ctx.state.doc);
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        ctx.state.narration_place(&s, i, shift);
        if double {
            if let Some(p) = s.piece(i) {
                ctx.state.narration.anchor = p.range.start;
                ctx.state.narration_place(&s, p.range.start + p.letters, true);
            }
        } else {
            ctx.state.narration.dragging = true;
            unsafe {
                let _ = SetCapture(ctx.editor_hwnd);
            }
        }
        sync(ctx, false);
        return true;
    }
    false
}

pub(super) fn drag(ctx: &mut EditorWindowCtx, layout: &EditorLayout, x: f32, y: f32) {
    if ctx.state.dialog == ActiveDialog::TranscriptReview {
        let Some(body) = layout.dialog_body_rect else { return };
        let to = y.clamp(body.y + 2., body.y + body.height - 2.);
        ctx.state.dialog_scroll_y = (ctx.state.dialog_scroll_y + (y - to).clamp(-25., 25.))
            .clamp(0., (layout.dialog_content_height - body.height).max(0.));
        let x = x.clamp(body.x + 8., body.x + body.width - 16.);
        if let Some(at) = sheet_hit(&layout.dialog_controls, x, to) {
            ctx.state.transcript_review.select(at, true);
        }
        return redraw(ctx);
    }
    let frame = layout.inspector_body_rect;
    let bottom = view::footer_y(&layout.inspector_controls).unwrap_or(frame.y + frame.height);
    let to = y.clamp(frame.y + 2., bottom.max(frame.y + 5.) - 2.);
    if (to - y).abs() > 1. {
        ctx.state.inspector_scroll_y = (ctx.state.inspector_scroll_y + (y - to).clamp(-25., 25.))
            .clamp(0., (layout.inspector_content_height - frame.height).max(0.));
        redraw(ctx);
    }
    if let Some(i) = sheet_hit(
        &layout.inspector_controls,
        x.clamp(frame.x + 13., frame.x + frame.width - 15.),
        to,
    ) {
        if i != ctx.state.narration.caret {
            let s = Sheet::new(&ctx.state.doc);
            ctx.state.narration_place(&s, i, true);
            sync(ctx, false);
        }
    }
}

pub(super) fn action(ctx: &mut EditorWindowCtx, a: Action) {
    if !available(ctx) {
        return;
    }
    if ctx.state.narration.generating() && a != Action::Cancel {
        return;
    }
    match a {
        Action::Record => {
            stop_playback(ctx);
            narration_mic::start(ctx);
        }
        Action::StopRecording => narration_mic::stop(ctx),
        Action::Cancel if ctx.narration_mic.is_some() => narration_mic::cancel(ctx),
        Action::Cancel if ctx.narration_generation.is_some() => narration_generate::cancel(ctx),
        Action::Generate => {
            stop_playback(ctx);
            ctx.state.refresh_credential_statuses(open_native_vault().as_ref());
            if let Err(err) = ctx.state.open_transcript_review() {
                ctx.state.status_banner = Some(err.to_string());
            }
            redraw(ctx);
        }
        _ => {
            stop_playback(ctx);
            let changed = matches!(a, Action::RestoreCut { .. } | Action::RemoveVoice(_) | Action::Erase | Action::Cut);
            ctx.state.narration.media_status.clear();
            ctx.state.narration_action(a);
            sync(ctx, changed);
        }
    }
    redraw(ctx);
}

fn put(ctx: &mut EditorWindowCtx, value: &str) {
    stop_playback(ctx);
    if let Err(e) = ctx.state.write_script(value) {
        ctx.state.narration.notice = e.to_string();
    }
    sync(ctx, true);
}

fn playback_shortcut(vk: u16, ctrl: bool, alt: bool) -> bool {
    vk == VK_SPACE.0 && ctrl && !alt
}

// TranslateMessage can queue a printable WM_CHAR for Ctrl+Space. Filter the
// original keydown before translation, since Ctrl may be up by the time the
// character is delivered. Still dispatch the keydown to the playback handler.
pub(super) fn consumes_playback_key(ctx: &EditorWindowCtx, vk: u16) -> bool {
    if vk != VK_SPACE.0 || !ctx.state.narration.focused || ctx.state.focused_input.is_some() {
        return false;
    }
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
    available(ctx) && playback_shortcut(vk, ctrl, alt)
}

pub(super) fn character(ctx: &mut EditorWindowCtx, unit: u16) -> bool {
    if !available(ctx) || ctx.state.focused_input.is_some() {
        return false;
    }
    let n = &ctx.state.narration;
    if n.generating() {
        return false;
    }
    if !n.focused {
        return false;
    }
    if (0xd800..=0xdbff).contains(&unit) {
        ctx.narration_input.surrogate = Some(unit);
        return true;
    }
    let ch = if let Some(hi) = ctx.narration_input.surrogate.take() {
        char::decode_utf16([hi, unit]).next().and_then(Result::ok)
    } else {
        char::from_u32(unit as u32)
    };
    if let Some(c) = ch.filter(|c| !c.is_control()) {
        put(ctx, &c.to_string());
    }
    true
}

pub(super) fn key(
    ctx: &mut EditorWindowCtx,
    vk: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
    repeat: bool,
) -> bool {
    if ctx.narration_mic.is_some() {
        // Every other key waits, so the take always fits the text it started in.
        if vk == VK_ESCAPE.0 {
            narration_mic::cancel(ctx);
        } else if !repeat
            && (vk == VK_RETURN.0
                || vk == VK_SPACE.0
                || ctx.state.shortcuts.match_keydown(vk, ctrl, shift, alt)
                    == Some(crate::shortcuts_store::ShortcutActionId::RecordVoiceover))
        {
            narration_mic::stop(ctx);
        }
        ctx.char_suppressor.suppress_next();
        return true;
    }
    if ctx.state.dialog == ActiveDialog::TranscriptReview {
        use crate::transcript_review::Command;
        let reading = ctx.state.transcript_review.reading();
        let cmd = match vk {
            _ if vk == VK_ESCAPE.0 => Command::Back,
            0x5a if ctrl && !shift && reading => Command::Undo,
            0x41 if ctrl && reading => Command::SelectAll,
            // Leave Tab, Enter and Save to the shared dialog handling, but
            // never undo the project underneath an open review.
            _ => return ctrl && (vk == 0x5a || vk == 0x59),
        };
        review_command(ctx, cmd);
        return true;
    }
    if !available(ctx) || ctx.state.focused_input.is_some() {
        return false;
    }
    let n = &ctx.state.narration;
    if n.generating() {
        // Keep playback, undo, save, timeline shortcuts and Escape available
        // to the editor. Cancellation is explicit in the progress card.
        return ctrl && vk == b'I' as u16;
    }
    if ctrl && vk == 0x49 {
        action(ctx, Action::Mode(Mode::Insert));
        return true;
    }
    if !n.focused {
        return false;
    }
    if alt {
        return !ctrl;
    }
    if ctrl && vk == 0x56 {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            if let Ok(text) = cb.get_text() {
                put(ctx, &text.replace("\r\n", "\n").replace('\r', "\n"));
            }
        }
        return true;
    }
    if ctrl && vk == 0x53 {
        return false;
    }
    if playback_shortcut(vk, ctrl, alt) {
        if !repeat {
            toggle_play_pause(ctx);
        }
        return true;
    }
    if ctrl && vk == VK_RETURN.0 {
        action(ctx, Action::Generate);
        return true;
    }
    if vk == VK_ESCAPE.0 {
        if view::menu(&current_layout(ctx, ctx.editor_hwnd).inspector_controls).is_some() {
            ctx.state.narration.menu_dismissed = true;
        } else {
            ctx.state.narration.blur();
        }
        redraw(ctx);
        return true;
    }
    if vk == 0x2d {
        let mode = if ctx.state.narration.mode == Mode::Insert {
            Mode::Overtype
        } else {
            Mode::Insert
        };
        action(ctx, Action::Mode(mode));
        return true;
    }
    if ctrl && (vk == 0x5a || vk == 0x59) {
        stop_playback(ctx);
        if vk == 0x59 || shift {
            ctx.state.redo();
        } else {
            ctx.state.undo();
        }
        let sheet = Sheet::new(&ctx.state.doc);
        ctx.state
            .narration_place(&sheet, sheet.at_time(ctx.state.timeline_sec), false);
        sync(ctx, true);
        return true;
    }
    let s = Sheet::new(&ctx.state.doc);
    ctx.state.narration.follow_time(&s, ctx.state.timeline_sec);
    let n = &ctx.state.narration;
    let pos = n.caret.min(s.text.len());
    let r = n.selection();
    if ctrl && vk == 0x41 {
        ctx.state.narration.anchor = 0;
        ctx.state.narration_place(&s, s.text.len(), true);
    } else if ctrl && (vk == 0x43 || vk == 0x58) {
        if !r.is_empty() {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                // The blanks of a silence are positions, not text.
                let text = s.slice(r);
                let lines: Vec<_> = text.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
                if cb.set_text(lines.join("\n")).is_ok() && vk == 0x58 {
                    if let Err(e) = ctx.state.erase_script(true) {
                        ctx.state.narration.notice = e.to_string();
                    }
                }
            }
        }
    } else if vk == VK_BACK.0 || vk == VK_DELETE.0 {
        stop_playback(ctx);
        let back = vk == VK_BACK.0;
        if ctrl && r.is_empty() {
            let target = s.word_deletion(pos, back);
            if target.is_empty() {
                return true;
            }
            ctx.state.narration.anchor = target.start;
            ctx.state.narration.caret = target.end;
        }
        if let Err(e) = ctx.state.erase_script(back) {
            ctx.state.narration.notice = e.to_string();
        }
    } else if vk == VK_RETURN.0 {
        put(ctx, "\n");
        return true;
    } else if [
        VK_LEFT.0, VK_RIGHT.0, VK_HOME.0, VK_END.0, VK_UP.0, VK_DOWN.0,
    ]
    .contains(&vk)
    {
        let to = if vk == VK_LEFT.0 {
            if !shift && !r.is_empty() {
                r.start
            } else if ctrl {
                s.piece(pos.saturating_sub(1)).map_or(0, |p| p.range.start)
            } else {
                pos.saturating_sub(1)
            }
        } else if vk == VK_RIGHT.0 {
            if !shift && !r.is_empty() {
                r.end
            } else if ctrl {
                s.pieces
                    .get(s.index(pos) + 1)
                    .map_or(s.text.len(), |p| p.range.start)
            } else {
                pos + 1
            }
        } else if ctrl && vk == VK_HOME.0 {
            0
        } else if ctrl && vk == VK_END.0 {
            s.text.len()
        } else {
            let lay = current_layout(ctx, ctx.editor_hwnd);
            let rows = lay
                .inspector_controls
                .iter()
                .filter_map(|c| match c.visual {
                    ControlVisual::Narration(Decoration::Row { first, last, .. }) => {
                        Some((first, last))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let Some(i) = rows.iter().position(|&(a, b)| a <= pos && pos <= b) else {
                return true;
            };
            if vk == VK_HOME.0 {
                rows[i].0
            } else if vk == VK_END.0 {
                rows[i].1
            } else {
                let j = if vk == VK_UP.0 {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(rows.len() - 1)
                };
                (rows[j].0 + (pos - rows[i].0)).min(rows[j].1)
            }
        };
        stop_playback(ctx);
        ctx.state.narration_place(&s, to, shift);
    } else {
        return true;
    }
    sync(
        ctx,
        vk == VK_BACK.0 || vk == VK_DELETE.0 || ctrl && vk == 0x58,
    );
    true
}

pub(super) fn tick(ctx: &mut EditorWindowCtx) {
    narration_generate::tick(ctx);
    if ctx.narration_input.project_id != ctx.state.doc.project.id {
        ctx.state.narration = Default::default();
        ctx.state.transcript_review = Default::default();
        ctx.narration_input = Input {
            project_id: ctx.state.doc.project.id.clone(),
            ..Default::default()
        };
    }
    if ctx.state.narration_panel() {
        // Same instant for the text cursor and the timeline, whoever moved last.
        let projection = ctx
            .state
            .transcript_projection
            .get(&ctx.state.doc, ctx.state.scene_dirty);
        if !ctx.state.narration.taking() {
            ctx.state.narration.follow_time(&projection.sheet, ctx.state.timeline_sec);
        }
        if ctx.state.narration.follow
            || (ctx.needs_render
                && ctx
                    .last_user_inspector_scroll
                    .is_none_or(|t| t.elapsed().as_secs_f32() > 2.5))
        {
            let at = if ctx.state.playing || !ctx.state.narration.focused {
                projection.sheet.at_time(ctx.state.timeline_sec)
            } else {
                ctx.state.narration.caret
            };
            if ctx.narration_input.playhead_row != Some(at) || ctx.state.narration.follow {
                ctx.narration_input.playhead_row = Some(at);
                ctx.state.narration.follow = false;
                ctx.layout_dirty = true;
                let layout = current_layout(ctx, ctx.editor_hwnd);
                let body = layout.inspector_body_rect;
                if let Some(rc) = view::row_at(&layout.inspector_controls, at) {
                    let end =
                        view::footer_y(&layout.inspector_controls).unwrap_or(body.y + body.height);
                    let delta = (rc.y - body.y).min(0.) + (rc.y + rc.height - end).max(0.);
                    if delta.abs() > 0.5 {
                        let max = (layout.inspector_content_height - body.height).max(0.);
                        ctx.state.inspector_scroll_y =
                            (ctx.state.inspector_scroll_y + delta).clamp(0., max);
                        redraw(ctx);
                    }
                }
            }
        }
    }
    let input = &mut ctx.narration_input;
    if let Some(rx) = &input.pending {
        let result = match rx.try_recv() {
            Ok(res) => res,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(anyhow::anyhow!("Rendu interrompu")),
        };
        input.pending = None;
        if let Err(e) = result {
            ctx.state.narration.notice = format!("Image figée · {e}");
        }
        ctx.state.scene_dirty = true;
        redraw(ctx);
    }
    let input = &mut ctx.narration_input;
    if input.check.is_some_and(|until| Instant::now() < until) {
        return;
    }
    input.check = Some(Instant::now() + std::time::Duration::from_secs(2));
    if let Some(job) = ctx
        .state
        .doc
        .timeline
        .clips
        .iter()
        .filter(|c| c.is_synth_speech())
        .filter_map(|c| pending_hold(&ctx.state.doc, &c.id))
        .find(|job| !input.failed.contains(&job.output))
    {
        let (tx, rx) = mpsc::channel();
        input.failed.insert(job.output.clone());
        input.pending = Some(rx);
        input.check = None;
        std::thread::spawn(move || {
            let _ = tx.send(job.render());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ctrl_space_is_consumed_before_text_translation() {
        assert!(playback_shortcut(VK_SPACE.0, true, false));
        assert!(!playback_shortcut(VK_SPACE.0, false, false));
        assert!(!playback_shortcut(VK_SPACE.0, true, true)); // AltGr
        assert!(!playback_shortcut(b'V' as u16, true, false));
    }
}
