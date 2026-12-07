# Plan — openscreen-mo8-image-editor: Trình chỉnh ảnh đầy đủ theo FastStone Capture 11.3

Spec: `spec.md` cùng thư mục (đã duyệt 07/12/2026). Danh mục chức năng: `features.csv`; bản đồ recon: `recon.md`.
Mọi số dòng dưới đây pinned tại commit `a63032cb6`; `impact` chạy trên chỉ mục GitNexus cũ hơn HEAD 1 commit (commit đó chỉ đổi tài liệu).

## Cách tiếp cận

### Hiện trạng đã xác minh từ nguồn
- **Trình edit ảnh hiện không mở được trong app.** `src/App.tsx:85-169` không có nhánh `windowType=screenshot`, nên cửa sổ chụp màn hình (vẫn được tạo tại `electron/windows.ts:916`) hiện trang giữ chỗ. `ScreenshotWorkspace` không có nơi nào gọi. Task đầu tiên là gắn lại.
- `ImageEditor.tsx` (1802 dòng) giữ toàn bộ state trong một component `ImageEditorSession`; `ImageAnnotationInspector.tsx` (478 dòng) là bảng thuộc tính; `editorDocument.ts` (424 dòng) là mô hình 7 loại chú thích, hoàn tác bằng ảnh chụp dataURL (tối đa 40 bước, 128 MB).
- Test hiện có: unit `editorDocument.test.ts`, `regionSelection.test.ts`; browser `editorDocument.browser.test.ts`, `imageEditorHandles.browser.test.tsx`, `ocrTextOverlay.browser.test.tsx` (chạy Chromium thật qua `vitest.browser.config.ts`, chưa có script npm nào gọi); e2e `tests/e2e/screenshot-editor.spec.ts` (cần build trước).

### Quyết định thiết kế
1. **Dựng module mới, không sửa tại chỗ.** Toàn bộ trình edit mới nằm trong `src/components/screenshot/editor/`. Sửa `ImageEditor.tsx` tại chỗ thực chất là viết lại một file 1802 dòng và không thể chia PR. File cũ (`ImageEditor.tsx`, `ImageAnnotationInspector.tsx`, `editorDocument.ts` và test của chúng) bị xoá ở task chuyển tiếp, sau khi các test tương đương đã chuyển sang module mới và qua.
2. **Ba lớp ảnh.**
   - Bitmap gốc: chỉ các thao tác phá hủy ghi vào đây (cắt, đổi kích thước, xoay, di chuyển hoặc tô vùng chọn, vẽ pixel).
   - Lớp phi hủy: đối tượng Draw, chỉnh màu và hiệu ứng (dưới dạng tham số), caption, viền, watermark, spotlight. Sửa lại và hoàn tác được cho tới khi xuất ảnh.
   - Lớp phủ không xuất: khung chọn, tay nắm, đường snaps, chữ OCR.
   - Xuất ảnh là ghép ba lớp ở độ phân giải gốc bằng cùng các hàm vẽ dùng cho xem trước.
3. **Lịch sử dạng lệnh**, thay cho ảnh chụp dataURL. Thao tác trên lớp phi hủy lưu trạng thái trước và sau (nhẹ). Thao tác phá hủy lưu bitmap trước và sau của vùng bị đổi (`ImageBitmap`, không mã hoá PNG). Giới hạn theo bộ nhớ (256 MB) và số bước (100).
4. **Vùng chọn là danh sách hình cộng một mặt nạ alpha.** Nhiều vùng chọn hợp thành một mặt nạ. Khi di chuyển hoặc sao chéo phần ảnh được chọn, pixel nằm trên một lớp nổi cho tới khi kết thúc thao tác.
5. **Pixel là hàm thuần trên canvas**, dùng chung cho xem trước và xuất ảnh. Trong khi kéo thanh chỉnh, áp dụng lên bản thu nhỏ (tối đa 2 MP); khi thả thì áp dụng lên ảnh gốc. Nếu còn chậm thì chuyển sang Web Worker (repo đã cấu hình worker ESM, không có CSP).
6. **Không dùng Rust compositor** cho trình edit ảnh: mọi thứ nằm trong renderer như hiện nay, tránh chạm native và không cần toolchain.
7. **State**: mỗi tab một thực thể `EditorSession` (class thuần: state, lệnh, lịch sử), kết nối React bằng `zustand` đã có trong repo. Không thêm thư viện state.
8. **Giao diện** dùng primitive có sẵn trong `src/components/ui/` (dropdown-menu, dialog, slider, tabs, color-picker), biểu tượng `lucide-react`, token màu trong `src/styles/design-tokens.css`. Không dùng bất kỳ tài nguyên nào của FastStone.
9. **Main process chỉ thêm, không sửa** phương thức và chữ ký cũ (xem bảng thay đổi: ba symbol mức HIGH).
10. **Phím tắt** nằm trong một bảng duy nhất (`shortcuts/shortcutMap.ts`). Phím một ký tự chỉ kích hoạt khi con trỏ không nằm trong ô nhập liệu. `Tab` chỉ vòng qua các tab khi focus đang ở vùng canvas, để điều hướng bàn phím trong thanh công cụ vẫn hoạt động. Trên macOS dùng Cmd cho các tổ hợp Ctrl.
11. **i18n**: namespace mới `imageEditor` (16 locale) cho toàn bộ chuỗi mới của trình edit; namespace `screenshot` cũ giữ cho phần chụp màn hình.
12. **Thư viện mới** (rule công ty: mỗi thư viện phải nêu lý do trong PR; repo chưa có thư viện nào cùng loại):
    - `pdf-lib` (MIT) cho gộp PDF. `canvas` và ffmpeg trong repo không tạo được PDF.
    - `utif` (MIT) cho đọc và ghi TIFF.
    - `omggif` (MIT) cho ghi GIF.
    - BMP và WEBP không cần thư viện: Chromium mã hoá được qua `canvas.toBlob`.
    - Nếu giấy phép hoặc chất lượng không đạt, hạ mục đó xuống could và ghi trong `features.csv`.

### Cấu trúc thư mục mới
```
src/components/screenshot/
├─ ScreenshotWorkspace.tsx        điều phối cửa sổ: chụp vùng, mở file, các tab
├─ ScreenshotRegionOverlay.tsx    giữ nguyên (chụp vùng)
├─ regionSelection.ts             giữ nguyên
├─ OcrTextOverlay.tsx             giữ, đưa vào lớp phủ không xuất
└─ editor/
   ├─ model/       types.ts, geometry.ts, history.ts
   ├─ pixel/       selection.ts, resize.ts, rotate.ts, floodFill.ts, adjust.ts,
   │               effects.ts, edge.ts, transparent.ts, colors.ts, combine.ts
   ├─ session/     EditorSession.ts, sessionStore.ts
   ├─ render/      EditorStage.tsx, objects/*.tsx, SelectionOutline.tsx,
   │               TransformHandles.tsx, SnappingGuides.tsx
   ├─ tools/       drawTools.ts, selectTool.ts, paintTools.ts   (trạng thái theo con trỏ)
   ├─ text/        textLayout.ts, curvedText.ts, fonts.ts
   ├─ io/          codecs.ts, pdf.ts, print.ts, files.ts
   ├─ shortcuts/   shortcutMap.ts, useEditorShortcuts.ts
   ├─ workspaces/  tabs.ts, workspaces.ts, recentFiles.ts
   └─ ui/          EditorShell.tsx, MenuBar.tsx, Toolbar.tsx, OptionBar.tsx,
                   StatusBar.tsx, TabBar.tsx, WorkspaceBar.tsx, dialogs/*.tsx
```

### Thứ tự làm
Tám đợt. Đợt 0 trả về một trình edit mới thay thế cái cũ với đúng chức năng hiện có và cửa sổ đã được gắn lại. Từ đợt 1 mỗi đợt chỉ thêm chức năng lên nền đó. Task 6 là điểm không quay lại được: sau khi nó merge, file cũ không còn.

### Kích thước PR
Rule là mỗi PR dưới 400 dòng thay đổi, lớn hơn phải ghi rõ lý do. Với tính năng này phần lớn PR sẽ trên 400 dòng vì hai lý do, ghi trong mô tả PR: (1) một lát cắt nhỏ hơn không tự build và test được (ví dụ lớp render tách khỏi mô hình); (2) mỗi PR thêm key i18n cho 16 file locale. Mỗi task dưới đây là một PR.

## Thay đổi
| Thành phần / symbol | Thay đổi | GitNexus impact (mức, số nơi gọi) |
|---|---|---|
| `App` (`src/App.tsx:85`) | thêm `case "screenshot"` để render `ScreenshotWorkspace` | UNKNOWN (0). Tìm kiếm văn bản: chỉ `src/main.tsx:34` gọi. Thêm nhánh, không sửa nhánh cũ. |
| `ScreenshotWorkspace` (`ScreenshotWorkspace.tsx:9`) | chuyển sang trình edit mới, quản lý tab; giữ luồng chụp vùng và mở file | UNKNOWN (0). Tìm kiếm văn bản: không có nơi gọi. |
| `ImageEditor`, `ImageEditorProps` (`ImageEditor.tsx:296`, `:81`) | xoá ở task 6 | UNKNOWN (0) và LOW (3). Nơi dùng: `ScreenshotWorkspace.tsx:124`, `imageEditorHandles.browser.test.tsx:55`, `ocrTextOverlay.browser.test.tsx:33`. |
| `ImageAnnotationInspector` (`ImageAnnotationInspector.tsx:97`) | xoá ở task 6; chức năng chuyển vào `OptionBar` | UNKNOWN (0). Nơi dùng: `ImageEditor.tsx:1425`. |
| `OcrTextOverlay` (`OcrTextOverlay.tsx:16`) | giữ; có thể đổi props để khớp kích thước hiển thị của stage mới | UNKNOWN (0). Nơi dùng: `ImageEditor.tsx:1755` (chuyển sang `EditorStage`). |
| `EditorDocument` (`editorDocument.ts:31`) | thay bằng `model/types.ts`; xoá ở task 6 | LOW (trực tiếp 3, tổng 21). |
| `Annotation` (`:7`), `DrawingTool` (`:3`), `EditorTool` (`:4`), `AnnotationOrder` (`:5`), `CropRect` (`:39`), `Point` (`:196`) | thay bằng union `DrawObject` và các type mới trong `model/types.ts`; xoá ở task 6 | `Annotation` MEDIUM (7/15); `Point` MEDIUM (6/11); `DrawingTool` LOW (1/11); `AnnotationOrder` LOW (1/2); `EditorTool` UNKNOWN (0, dùng tại `ImageEditor.tsx:65,309,792,1179`); `CropRect` **CRITICAL** (9/20). |
| `normalizeRotation` (`:98`), `limitHistory` (`:47`), `clampCrop` (`:67`), `cropAnnotations` (`:80`), `rotateAnnotations` (`:88`), `placeAnnotation` (`:108`), `duplicateAnnotation` (`:125`), `nudgeAnnotation` (`:154`), `reorderAnnotation` (`:173`), `annotationHandles` (`:257`), `resizeAnnotation` (`:271`), `transformAnnotation` (`:315`), `clearsSelection` (`:210`), `exportImageCanvas` (`:394`), `encodeImage` (`:413`), `ANNOTATION_NAME` (`:202`), `ANNOTATION_HANDLE_NAME` (`:203`) | logic còn dùng được chuyển vào `model/geometry.ts` và `io/codecs.ts`; phần còn lại xoá ở task 6 | `normalizeRotation` MEDIUM (6/12); `limitHistory` LOW (3/22); `annotationHandles` LOW (2/5); `resizeAnnotation` LOW (2/4); các hàm còn lại LOW (trực tiếp 1); `ANNOTATION_NAME`, `ANNOTATION_HANDLE_NAME` UNKNOWN (0, dùng tại `ImageEditor.tsx:54-55` và 2 file test). |
| `ScreenshotService` (`electron/native-bridge/services/screenshotService.ts:284`) | thêm phương thức: `pickImages`, `saveImageBytes`, `printImage`, `openFolder`, `getEditorPreferences`, `setEditorPreferences`. Không đổi phương thức cũ. | **HIGH** (trực tiếp 2: `nativeBridge.ts`, `registerNativeBridgeHandlers`; tổng 12). Giảm rủi ro: chỉ thêm; `screenshotService.test.ts` giữ nguyên và phải xanh. |
| `registerNativeBridgeHandlers` (`electron/ipc/nativeBridge.ts:941`) | thêm các action mới vào nhánh `screenshot` | LOW (1/5). |
| `NativeBridgeRequest` (`src/native/contracts.ts:557`) | thêm thành viên cho action mới; thêm type `EditorPreferences` | UNKNOWN (0). Tìm kiếm văn bản: `client.ts`, `compositorViewClient.ts`, `preload.ts`, `electron-env.d.ts`, `nativeBridge.ts`. Chỉ thêm thành viên union. |
| `ScreenshotFormat` (`src/native/contracts.ts:1185`) | **không sửa.** Định dạng mới đi qua action `saveImageBytes`. | **HIGH** (trực tiếp 1, tổng 126). Giảm rủi ro: không mở rộng union `"png" \| "jpeg"`. |
| `nativeBridgeClient` (`src/native/client.ts:445`) | thêm phương thức dưới `screenshot` | UNKNOWN (0). Tìm kiếm văn bản: 64 file trong `src/` dùng. Chỉ thêm thuộc tính. |
| `AppSettingsStore` (`electron/app-settings.ts:192`), `AppSettingsSnapshot` (`:69`) | thêm trường tuỳ chọn `editorPreferences` có giá trị mặc định và một phương thức `setEditorPreferences` | **HIGH** (trực tiếp 7, tổng 24). Giảm rủi ro: trường mới tuỳ chọn nên file JSON cũ vẫn đọc được; không đổi phương thức cũ; `app-settings.test.ts` xanh. |
| `I18N_NAMESPACES` (`src/i18n/config.ts:21`) | thêm `"imageEditor"` | UNKNOWN (0). Tìm kiếm văn bản: `config.ts`, `loader.ts`. |
| `src/i18n/locales/*/imageEditor.json` (16 file mới), `src/i18n/locales/*/screenshot.json` | chuỗi mới của trình edit | Tài nguyên, không có symbol. `i18n:check` bắt buộc đủ key ở mọi locale. |
| `docs/engineering/screenshot-editor.md` | viết lại theo trình edit mới | Tài liệu. |

**Ghi chú về `CropRect` (CRITICAL).** Đồ thị gộp interface TypeScript này với struct Rust `shim::CropRect` trong `electron/native/pipewire-capture/`, nên các hàm Rust `stage`, `run`, `content_rect` bị tính là nơi gọi. Tìm kiếm văn bản cho thấy trong TypeScript `CropRect` chỉ được dùng tại `editorDocument.ts:39,72,80` và import tại `ImageEditor.tsx:59,324`. Plan vẫn ghi mức CRITICAL như đồ thị báo. Cách giảm rủi ro: không đụng file Rust nào; giữ type `{x, y, width, height}` cùng tên trong `model/types.ts` suốt giai đoạn chuyển tiếp; kiểm bằng `npx tsc --noEmit` ở mỗi PR.

**Mức HIGH và CRITICAL đã báo người dùng trước khi sửa** (quy tắc 4 trong `AGENTS.md`): `ScreenshotService`, `AppSettingsStore`, `ScreenshotFormat`, `CropRect`.

## Schema / API
- Database migration: không.
- File cài đặt app (JSON trong `userData`): thêm trường tuỳ chọn, tương thích ngược.
  ```ts
  interface EditorPreferences {
    wheelZooms: boolean;                                    // con lăn: thu phóng hay cuộn
    workspaces: { enabled: boolean; items: { name: string; folder: string }[] };
    recentImages: string[];                                 // tối đa 9, dùng cho Alt+1..9
  }
  ```
- Native bridge, domain `screenshot`, chỉ thêm action:

  | action | payload | kết quả | việc ở main |
  |---|---|---|---|
  | `pickImages` | không | `ScreenshotImage[]` | hộp thoại mở nhiều file; kiểm giới hạn kích thước hiện có (64 MB, 40 MP, 16384 px) |
  | `saveImageBytes` | `{bytes: string (base64), defaultName, filters}` | `{canceled: boolean, filePath?: string}` | hộp thoại lưu rồi ghi file |
  | `printImage` | `{dataUrl, title}` | `void` | cửa sổ ẩn, gọi `webContents.print` với `silent: false` |
  | `getEditorPreferences` | không | `EditorPreferences` | đọc từ `AppSettingsStore` |
  | `setEditorPreferences` | `Partial<EditorPreferences>` | `EditorPreferences` | ghi vào `AppSettingsStore` |
  | `openFolder` | `{path}` | `void` | mở thư mục của workspace (Shift+W) |

  Các action và phương thức hiện có (`capture`, `captureRegion`, `getRegionSelection`, `completeRegionSelection`, `openWindow`, `openImage`, `saveImage`, `copyImage`, `recognizeText`) giữ nguyên chữ ký và hành vi.
- Tài liệu trình edit (trong bộ nhớ, mỗi tab một bản): `bitmap`, `width`, `height`, `zoom`, `filePath`, `dirty`, `selection` (danh sách hình và mặt nạ), `floating` (pixel đang di chuyển), `objects[]` (union `DrawObject`), `adjustments` (tham số), `caption?`, `edge?`, `spotlight?`, `history`. Không có định dạng file dự án (ngoài phạm vi spec).
- Định dạng file: đọc và lưu PNG, JPEG, WEBP, BMP, GIF (should), TIFF (should); PDF chỉ để xuất qua gộp PDF.

## Rule và skill áp dụng
- `get_rules("sso-admin/openscreen")`: rule toàn cục (không hardcode secret; commit `<type>(<scope>): <mô tả>`; dependency mới phải nêu lý do trong PR; không pin `latest`) và rule r2-transit (không liên quan).
- Skill `pr-workflow`: nhánh `feat/<mã>-<mô tả>`; PR dưới 400 dòng hoặc ghi rõ lý do; mô tả PR có What, Why, How, Risk; 1 approval.
- Skill `ins-feature`: quy trình spec → plan → task → code → tự kiểm → PR.
- `get_skills` cho việc này chỉ trả các skill không liên quan (ins-hdsd, str-devexpress-to-insui, ins-str-deploy, schema-drift-guard).
- Quy ước repo (`AGENTS.md`): Biome (tab, dấu nháy kép, 100 cột); không thêm `any`; hook phải gọi ở cấp cao nhất của component; test đặt cạnh source; chạy typecheck hai cấu hình; chỉ chạy test liên quan khi làm, chạy trọn bộ một lần trước PR; `npm run i18n:check` sau khi sửa file dịch.
- Mỗi symbol bị sửa trong từng task phải chạy `impact` trước khi sửa; `detect_changes` trước commit.

## Rủi ro và cách kiểm chứng
- **Bốn symbol mức cao** (`ScreenshotService`, `AppSettingsStore`, `ScreenshotFormat`, `CropRect`): chỉ thêm, không sửa chữ ký cũ. Kiểm chứng: `screenshotService.test.ts` và `app-settings.test.ts` giữ nguyên và xanh; `npx tsc --noEmit` và `npx tsc -p tsconfig.test.json --noEmit` xanh ở mỗi PR.
- **Mất tính năng hiện có khi chuyển tiếp** (OCR, snaps, che, chèn ảnh, xuất đúng độ phân giải gốc): task 6 chỉ merge khi mọi browser test đã chuyển và e2e `screenshot-editor.spec.ts` viết lại pass.
- **Chậm trên ảnh lớn** khi áp dụng filter: xem trước trên bản thu nhỏ, áp dụng ảnh gốc khi thả. Đo bằng browser test trên ảnh 1920×1080 và 3840×2160; nếu một lần cập nhật xem trước quá 250 ms thì chuyển sang Web Worker. Ghi số đo vào beads.
- **Chất lượng hình ảnh** của torn edge, chữ chạy theo đường cong, callout: mỗi hiệu ứng có một test ảnh so với pixel mong đợi, cộng một lần pass tay bằng computer-use ở task cuối.
- **Phím tắt một ký tự** kích hoạt nhầm khi đang nhập chữ, hoặc `Tab` làm hỏng điều hướng bàn phím: unit test cho bảng phân giải phím (đủ các trường hợp focus) và e2e gõ chữ trong hộp text.
- **Danh mục công cụ 11.3 chưa đối chiếu trên app thật**: mỗi PR cập nhật cột `clone` trong `features.csv`; task 32 rà theo tiêu chí parity trong spec.
- **Môi trường**: checkout chưa có `node_modules` nên chưa build và test được. `npm install` đặt lại `core.hooksPath` về `.husky/_`, làm cổng spec pre-commit và hook beads ngừng chạy. Task 0 xử lý cả hai.
- **In trên Linux**: Electron có thể không hiện hộp thoại in hệ thống. Kiểm trên Windows (máy có sẵn); macOS và Linux ghi vào checklist pass tay.
- **Thư viện mới**: nếu giấy phép không tương thích hoặc bảo trì dừng thì hạ mục xuống could; ghi lại trong `features.csv`.
- **Quy mô**: 33 task, nhiều PR trên 400 dòng. Nếu tiến độ chậm hơn dự kiến, dừng lại và báo, không tự gộp đợt.

## Task (tạo trong Beads sau khi plan được duyệt)
Mỗi task: tên, file đụng, test phải pass. Thứ tự là thứ tự phụ thuộc.

**Đợt 0: môi trường, nền móng, gắn cửa sổ**
1. Chuẩn bị môi trường: `npm install`; đặt lại `git config core.hooksPath` về `.beads/hooks`; chạy typecheck hai cấu hình và `npx vitest --run src/components/screenshot electron/native-bridge/services` làm baseline; ghi kết quả vào beads. Không có PR.
2. Mô hình tài liệu và lịch sử: `editor/model/types.ts`, `geometry.ts`, `history.ts`. Test: unit node cho hình học (cắt, xoay, điểm điều khiển) và lịch sử (hoàn tác, làm lại, giới hạn bộ nhớ).
3. Thao tác pixel thuần: `editor/pixel/*.ts`. Test: unit cho toán; browser test (Chromium thật) cho kết quả pixel của cắt/sao chép vùng có mặt nạ, resize, xoay, lật, nền trong suốt.
4. Khung trình edit và phiên làm việc: `editor/session/*`, `editor/shortcuts/*`, `editor/ui/EditorShell.tsx`, `MenuBar`, `Toolbar`, `OptionBar`, `StatusBar`; namespace i18n `imageEditor` (16 file). Test: unit cho bảng phím tắt; browser test cho khung và thanh công cụ.
5. **Task 5: canvas và đối tượng hiện có trên nền mới**: `editor/render/*`, `editor/tools/*`. Chuyển 7 loại chú thích, cắt ảnh, xoay 90°, chèn ảnh, snaps, xuất đúng độ phân giải gốc. Test: chuyển `imageEditorHandles.browser.test.tsx`, `editorDocument.browser.test.ts`, `editorDocument.test.ts` sang module mới.
6. **Task 6: gắn cửa sổ và chuyển tiếp** (sau task 5): thêm `case "screenshot"` vào `App.tsx`; `ScreenshotWorkspace.tsx` dùng trình edit mới; đưa `OcrTextOverlay` vào stage mới; xoá `ImageEditor.tsx`, `ImageAnnotationInspector.tsx`, `editorDocument.ts` và test cũ; viết lại `tests/e2e/screenshot-editor.spec.ts`. Test: toàn bộ unit, browser và e2e pass.

**Đợt 1: vùng chọn và xem ảnh**
7. Thu phóng và di chuyển: phím 0, 1, Space, /, 2–9, Z, +, −; kéo chuột phải; thiết lập con lăn (cần `getEditorPreferences`, `setEditorPreferences`).
8. Chế độ chọn nhiều dạng và nhiều vùng chọn; phím mũi tên và Shift+mũi tên; Ctrl+D bỏ chọn.
9. Thao tác vùng chọn: di chuyển, Ctrl+kéo bản sao, Alt+kéo khung; cắt, chép, dán; chọn tất cả; xóa; tô màu; Shift+S lưu phần chọn; X hoặc Enter cắt ảnh.

**Đợt 2: Draw đầy đủ**
10. Thuộc tính chung của đối tượng trong `OptionBar`: độ đậm, đổ bóng, bo góc, kiểu đầu mũi tên, nền, viền; ghi nhớ giá trị dùng cuối.
11. Hình: ellip (viền, đặc), đa giác, polyline, chữ L, bracket, tẩy.
12. Chữ: hộp chữ ba dạng (vuông, bo góc, oval), callout có đuôi, chữ chạy theo đường cong; dùng 5 font đóng gói của repo (`src/lib/textFonts.ts`).
13. Mũi tên cong và đường cong có điểm điều khiển.
14. Highlighter khung và nét (có blur); số thứ tự tự tăng; con dấu số và chữ; emoji.
15. Watermark chữ và ảnh; kính lúp; (could) con trỏ chuột.

**Đợt 3: biến đổi, màu, hiệu ứng**
16. Resize (Ctrl+R); xoay 90°, 180°, 270°; lật ngang, dọc; xoay góc tùy ý; kích thước canvas.
17. Menu Color: sáng tối và tương phản, ánh sáng, bão hòa; áp dụng lên toàn ảnh hoặc vùng chọn; đếm màu; giảm số màu.
18. Menu Effect: làm nét, làm mờ, âm bản, thang xám, sepia; (could) vẽ dầu, phác thảo, phản chiếu.

**Đợt 4: che, làm nổi, trang trí**
19. Làm mờ hoặc khảm vùng chọn (B); spotlight (O); nền trong suốt (Ctrl+T); (could) clone tool.
20. Caption (T): hộp thoại chữ, vị trí, viền, font, canh lề.
21. Edge (G): torn edge, fade edge, khung, bóng đổ; (could) tự động áp viền và watermark cho ảnh chụp mới.
22. Paint: bút pixel, tẩy pixel, tô loang, hình, chữ.

**Đợt 5: nhiều ảnh và xuất**
23. Lưu và mở định dạng, chọn chất lượng JPEG: PNG, JPEG, WEBP, BMP; action `pickImages`, `saveImageBytes`.
24. (should) GIF và TIFF với `omggif`, `utif`.
25. Tabs: nhiều ảnh, Q, chuyển tab, chỉ báo chưa lưu, Ctrl+Shift+S, file gần đây (Alt+1…9, Alt+A).
26. Ghép ảnh (Ctrl+H).
27. Gộp PDF (Ctrl+G) với `pdf-lib`.
28. In (Ctrl+P): trang xem trước và action `printImage`.

**Đợt 6: workspace**
29. Cài đặt trình edit và workspace: bật, đặt tên, thư mục mặc định (hộp thoại trong cửa sổ chụp; `AppSettingsStore`).
30. Thanh workspace: chuyển, di chuyển và sao chép tab, dấu sao, Shift+W (`openFolder`), Ctrl+F12.

**Đợt 7: hoàn thiện**
31. Dịch thật 14 ngôn ngữ còn lại trong `imageEditor.json`; `npm run i18n:check` pass.
32. Rà đối chiếu parity với FastStone có giấy phép; cập nhật `features.csv`; làm các mục could còn lại nếu người duyệt đồng ý.
33. Viết lại `docs/engineering/screenshot-editor.md`; pass tay bằng computer-use trên Windows theo luồng chụp → edit → lưu / PDF / in; ghi kết quả.

## Người duyệt
- Tech lead: huanld — ngày duyệt: 07/12/2026
