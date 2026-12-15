# Product & UX Design Spec

## 1. Visual Language (Zero-Chrome + Dark Translucent)

- **Palette**: Dark translucent charcoal card (`#14161AE0`), hairline border (`#FFFFFF1C`), soft light text (`#E6E8EC`), completed/muted text (`#E6E8EC55`).
- **Typography**: Unified `13px` body font across active and completed items (`Microsoft YaHei UI` on Windows). Never shrink completed item text size.
- **Priority Indicator**: `4px × 20px` left color bar — Normal (`transparent`), High (`#F5A623`), Urgent (`#F25F5C`). Click bar to cycle `0 → 1 → 2`, or prefix new input with `!` / `!!`.
- **Icons**: Consistent minimalist vector stroke/fill style across Pin (thumbtack), Gear (6-tooth cogwheel), Checkmark, Trash-can (delete, strictly right-aligned), and Chevron (`▾`/`▴`).

## 2. Desktop Window Behavior (`todoru-desktop`)

### Tucked State (D-Shaped Semi-Circle Tab)
- When snapped to any monitor edge (outer edge or dual-monitor middle seam) and auto-tucked, collapses into a `26×96` logical window showing a dark translucent D-shaped rounded ear (`#1C2028E8`) with a bright rim (`#D8DEE977`) and crisp vertical `t o d o r u` lettering, clearly visible on both light and dark wallpapers.
- Hovering expands the card (`120ms` on outer screen edges; `220ms` on dual-monitor inner seams to prevent accidental expansion during fast cross-screen cursor sweeps).

### Free-Floating vs. Magnetic Snap (With Dual-Monitor Break-Through)
- The entire top bar (`24px`, excluding right Pin & Gear buttons) is freely draggable anywhere across single or multiple monitors.
- **Outer monitor edges**: Generous `42px` magnetic snap + boundary clamp.
- **Dual-monitor inner seams**: Gentle `26px` snap so you can dock and fold on either side of the middle seam, with a `36px` break-through threshold so continuing to drag smoothly crosses into the neighboring monitor.
- Edge & corner handles (`5px` left/right/bottom, `8px` bottom corners) resize width (`220–640px`) and height (`120px–88%` screen height).

### Auto-Tuck Rules
- **Free-floating (`edge == None`)**: Never auto-tucks.
- **Snapped to an outer edge (`edge == Left | Right`)**:
  - Auto-tucks `350ms` after cursor leaves the window (including while Settings is open!).
  - **Blocks auto-tuck only when**: Pinned (`📌`), dragging/resizing, or the OS window is in the foreground **and** an input is actively focused (quick-add, inline todo edit, or token input) or draft text is non-empty.
  - Clicking any other OS window immediately commits active inline edits and releases focus so auto-tuck resumes.

### Task Interactions & Pages
- **Page Tab Bar (below top drag bar, `26px`)**:
  - Built-in **「默认」** tab sits first (non-deletable), followed by custom pages and a `+` button; supports horizontal scrolling + mouse wheel scrolling and remembers the last active page across restarts.
  - Drag custom tabs horizontally to reorder them; right-click a custom tab to **重命名** or **删除分页** (empty pages show `取消 / 确认删除`; non-empty pages show `确认并移回默认 / 确认并删除待办 / 取消`).
  - Drag any **top-level** todo onto another tab to move it (along with its sub-todos) to that page while staying on the current page. Sub-todos cannot cross pages independently.
- **Priority-Constrained Drag Reordering**:
  - Left-drag any active todo (`> 6px`) to manually reorder via midpoint `sort_order`. Top-level todos reorder strictly within their `(page, priority)` tier (treating parent+children as atomic blocks); sub-todos reorder strictly within their `(parent, priority)` tier.
- **Unified Right-Click Context Menu**:
  - Right-clicking any active todo row opens a dark translucent menu with: ① **优先级** (`紧急 / 重要 / 普通` one-click pills), ② **归档**, ③ **固定展开 / 取消固定展开** (parents with sub-todos only), ④ **增加子待办**, ⑤ **移动到分页 ▸** (top-level todos when custom pages exist), ⑥ **删除**. Left-clicking the 4px priority bar remains as a quick-cycle shortcut.
- **Complete**: Click left circle `○` → **instant archive** (0 delay) into completed history grouped by local completion date (`MM-dd`), newest first (filtered per active page).
- **Delete**: Hover row → click right-aligned trash-can icon.
- **Multiline Todos & Scrollable Editors**:
  - Every todo (active, sub-todo, and completed) **directly expands and wraps to show all lines in full** with no single-line `···` truncation; left checkboxes and trailing action icons stay top-aligned with line 1 while the 4px priority bar spans the full row height.
  - Quick-add, inline edit, and inline sub-todo inputs all share a unified `MultiLineInput` component (`Shift + Enter` for newline, `Enter` to submit, `Esc` to cancel): rows grow smoothly with wrapped text up to a generous max height (`132px` quick-add / `180px` inline edit / `110px` sub-input), and beyond that scroll smoothly via both mouse wheel and automatic cursor-tracking (`cursor-position-changed`) with a minimal 2px scroll thumb so you can freely navigate back and forth to edit long content.
  - **Single-click** any leaf task text (or double-click a parent with sub-todos) to edit inline in-place with zero vertical baseline jump; clicking anywhere else or pressing `Enter` commits; `Esc` cancels.
- **Single-Level Sub-Todos (Single-Open Accordion + Pin-Expanded Groups, Zero Persistent Empty Input)**:
  - Strict **1-level hierarchy** (`parent_id`); unpinned groups follow single-open accordion (at most 1 unpinned group expanded at a time), while any parent with sub-todos can be **pinned permanently expanded** via its trailing thumbtack icon (persisted locally across restarts).
  - **Unified Row Hover & Zero-Jitter Trailing Order** (left → right: `[n/m]` `[📌]` `[+]` `[🗑]`):
    - `n/m` is pure static progress text (no highlight, not clickable, shown only when sub-todos exist).
    - `📌` pin-expand thumbtack (shown only when sub-todos exist) sits to the left of `+`; `+` and `🗑` occupy fixed right-end columns aligned vertically across all rows so nothing ever jumps on hover.
    - Hovering anywhere on a row lights up a unified soft white background highlight without flickering across child controls.
  - **Select to expand**: clicking an unpinned parent title toggles its expanded children with **no dangling empty input row**; double-clicking the parent title edits it inline (normal todos & sub-todos remain single-click to edit). Pinned parents stay expanded until unpinned via their thumbtack icon.
  - **Trailing `+` on every active row**: clicking `+` on a parent/normal row opens an on-demand focused sub-todo input at the end of that group; clicking `+` on a child row inserts an on-demand focused sibling input directly underneath it. Empty `Enter`, `Esc`, clicking away, or losing OS foreground immediately dismisses the temporary input row so zero empty inputs ever linger.
  - **Manual parent completion**: completing all sub-todos never auto-archives the parent (long-running tasks remain open until you manually check the parent).
  - Completed sub-todos archive immediately into the bottom `▾` history prefixed with `Parent / Sub`.
- **Completed Section**: Downward chevron `▾` divider sits **above** the bottom input box so the input stays anchored at the bottom. Auto-height caps at **50% screen height** with smooth internal scrolling.
- **Global Hotkey**: `Alt + Space` expands and focuses quick-add from anywhere; `Esc` tucks back.

### System Tray & Settings
- **Tray Menu**: `状态：已同步 / 未同步` (clicking opens Settings with error detail), `Pin` (checkable), `Settings`, `Exit`.
- **Settings Panel** (reachable from Gear icon or Tray):
  1. Sync status banner (`已同步` / `未同步 · <reason>`) with an instant **「重试 / 刷新」** button that immediately interrupts reconnect backoff.
  2. Import Token (`todoru://https://host#token`) + checkbox **`导入时清空当前待办`** (checked by default; unchecking merges local todos into the imported account).
  3. Export Token (instant native clipboard copy with `已复制 ✓` feedback).
  4. Launch at Startup toggle (`HKCU\...\Run`).
  5. **Silent Auto-Update** toggle (enabled by default) + configurable **Update Proxy** (defaults to `127.0.0.1:7890`; tries proxy first with a fast timeout and automatically falls back to direct GitHub connection) + version / manual check button.

## 3. Android UX (`android/`)

- **Zero-Config Onboarding**: Automatically bootstraps a personal token from the built-in server URL on first launch; Settings supports Export Token, Import Token (with clear/merge option), Silent Auto-Update toggle, and Update Proxy (`127.0.0.1:7890` → direct fallback).
- **Unified Interactions (Main App & Floating Edge Overlay)**:
  - **Page Tab Strip**: Horizontally scrollable `[默认] [自定义页...] [+]` bar below the top strip, persisting active page. Long-press a custom tab and release to rename/delete (2-option confirm when empty, 3-option confirm when non-empty), or long-press and drag horizontally to reorder tabs.
  - **Tap Left Circle `○`**: Direct archive/unarchive (retained for quick intentional check-off).
  - **Tap Left Priority Bar**: Quick-cycle priority (retained).
  - **Swipe Left or Right**: Opens the **Unified Dark Context Menu** (matching PC: ① Priority pills `紧急 / 重要 / 普通`, ② Archive/Restore, ③ Pin Expand, ④ Add Sub-Todo, ⑤ Move to Page, ⑥ Delete) — eliminates accidental swipe-to-archive while freeing long-press for drag!
  - **Long-Press + Drag**: Reorder within the same priority tier (and same parent for sub-todos), or drag a top-level todo upward onto a tab chip to move it (and its sub-todos) to that page.
  - **Tap Text**: Parent with sub-todos expands/collapses; leaf opens scrollable multi-line edit dialog. Every todo row expands directly to display full multi-line text without single-line truncation, and bottom quick-add bars support multi-line auto-growing input with an inline `↑` submit button.
- **Global Floating Edge Overlay (`FloatingEdgeService`)**:
  - Toggleable in Settings (**「侧边悬浮：开/关」**, off by default).
  - Uses `SYSTEM_ALERT_WINDOW` + minimal `specialUse` foreground service to render a matching dark D-shaped pull-tab with vertical `t o d o r u` lettering over any app.
  - **Omni-Directional Drag & Edge Snap**: Drag the tab freely up/down/left/right; on release it snaps to the nearest screen edge (left or right), mirrors its rounded shape and expanded card direction (`‹` / `›`), persists its side & Y position, and declares `setSystemGestureExclusionRects` (Android 10+) so edge-back gestures don't hijack drags. Tap to expand, swipe rows to archive, drag card top strip vertically to reposition, tap outside to collapse.
