# Recon map: FastStone Capture 11.3 — trình edit ảnh (Windows desktop)

Scope: trình edit ảnh có sẵn của FastStone Capture 11.3: Draw/chú thích, vùng chọn, biến đổi ảnh, màu, hiệu ứng, che và làm nổi, viền/caption/watermark, Paint, tab, workspace, xuất (lưu, ghép ảnh, gộp PDF, in).
For: OpenScreen, nhánh `internal-on-2.4.0`; thay trình edit ảnh cơ bản trong `src/components/screenshot`.
Date: 2026-12-07

## Mức độ tin cậy của bản đồ này

**Chưa quan sát được app thật.** Toàn bộ màn hình và luồng dưới đây dựng từ tài liệu. Mục ghi "tài liệu" nghĩa là chỉ thấy trong tài liệu, chưa thấy trên giao diện. Danh mục chính xác của bản 11.3 phải lập từ bản có giấy phép (xem mục "Chưa đối chiếu được").

## Sources

| # | source | URL / đường dẫn | notes |
| --- | --- | --- | --- |
| 1 | Help chính hãng đi kèm 11.3 | `C:\Users\huanld\Downloads\FSCapture113\FSCapture113\FSCaptureHelp.chm` (giải nén ra thư mục tạm, không lưu trong repo) | Chủ đề "Editor and Keyboard Shortcuts", "Features", "Workspaces", "Settings". Đúng phiên bản; phần Draw chỉ nêu tóm tắt. |
| 2 | Trang sản phẩm | https://www.faststone.org/FSCaptureDetail.htm | Phiên bản 11.3 (2026-07-29). Nhãn lấy qua công cụ tóm tắt nên có thể lệch chữ. |
| 3 | Giấy phép | `LicenseAgreement.txt` trong thư mục trên | Dùng thử 30 ngày; cấm decompile, disassemble, reverse engineering. |
| 4 | Tutorial của bên thứ ba, bản 6.9 (2011) | https://www.faststonesoft.net/DN/FSC_Tutorial.pdf | Mục 16 "Image Editor and Draw Tool" (tr. 32–44). Chỉ dùng để hiểu mô hình thao tác cơ bản. |
| 5 | Hướng dẫn Draw board của bên thứ ba, bản cũ | https://www.imagingtips.com/faststone/controlbar/draw/0100draw.shtml | Công cụ và thanh tùy chọn của bản cũ. |
| 6 | App thật trên máy người dùng | `...\FSCapture113\FSCapture.exe` (chữ ký FastStone Corporation hợp lệ, chạy portable) | **Chưa quan sát được.** Bản dùng thử đã hết hạn: hiện "Trial Period Has Expired!"; sau khi bấm Close thì chương trình thoát. |

Không dùng và không nên dùng cho đích này:

- Decompile hay phân tích binary: vi phạm giấy phép; ngoài ra skill REA không có MCP trong phiên và CLI của nó lỗi (`ERR_MODULE_NOT_FOUND` trong `rea-agents@6.7.0`).
- Bóc file dữ liệu riêng của FastStone (`Draw.db`, `*.fslang`): tài sản có bản quyền, và không cần thiết.

## Core loop

Chụp hoặc mở một ảnh → chọn vùng, chèn chú thích hoặc hiệu ứng → lưu, sao chép, ghép, gộp PDF hoặc in.

## Screens

| ID | screen | route / how to reach | purpose | key components | states seen |
| --- | --- | --- | --- | --- | --- |
| S01 | Cửa sổ trình edit | ảnh được gửi tới Editor sau khi chụp, hoặc "Open File in Editor" | nơi mọi thao tác edit | thanh công cụ (Save As, chế độ chọn, Zoom In, Zoom Out, Zoom %, Draw, Caption, Edge, Resize, Paint); menu File, Edit, Color, Effect; khung ảnh; thanh trạng thái (zoom %) | tài liệu (help 11.3, ảnh `Toolbar.gif`; ảnh chụp 6.9) |
| S02 | Nút thả xuống chế độ chọn | mũi tên bên cạnh nút chọn | đổi kiểu vùng chọn | danh sách chế độ | tài liệu (ảnh `SelectModeList.gif`; chưa đọc được các mục) |
| S03 | Draw: thả xuống và thanh tùy chọn | phím D hoặc bấm Draw | chọn công cụ vẽ, chỉnh thuộc tính | danh sách công cụ; thanh tùy chọn: Nền, Viền, Độ đậm, Màu, Độ rộng, Kiểu mũi tên, Bo góc, Đổ bóng, Làm mờ | tài liệu (help 11.3; ảnh `FSCAnnotation.gif`; chi tiết từ bản 6.9) |
| S04 | Caption | phím T | thêm caption trên hoặc dưới ảnh | hộp thoại: chữ, vị trí, viền và màu, cỡ viền, font, màu chữ, canh lề, xem trước | tài liệu (6.9 chi tiết; 11.3: "Add image caption") |
| S05 | Edge | phím G | hiệu ứng viền, khung, bóng đổ | torn edge, fade edge, frame, drop shadow | tài liệu (trang sản phẩm) |
| S06 | Resize | Ctrl+R | đổi kích thước ảnh | hộp thoại kích thước | tài liệu (help 11.3) |
| S07 | Paint | nút Paint | vẽ tay cơ bản | chưa rõ | tài liệu (ảnh `Toolbar.gif`; 6.9: Paint Can tô màu) |
| S08 | Menu Edit | thanh menu | hoàn tác, cắt, chép, dán, chọn tất cả | danh sách lệnh | tài liệu (6.9); 11.3 chưa đối chiếu |
| S09 | Menu Color | thanh menu | sáng tối, ánh sáng, đếm và giảm màu | danh sách lệnh và flyout | tài liệu (6.9; trang sản phẩm nhắc "Adjust Lighting") |
| S10 | Menu Effect | thanh menu | làm nét, blur, sepia, negative, hiệu ứng nghệ thuật | danh sách lệnh | tài liệu (trang sản phẩm); tên menu là suy luận |
| S11 | Thanh tab | trên cửa sổ trình edit | nhiều ảnh song song | nút + (tab mới, phím Q), nút đóng tab | tài liệu (help 11.3) |
| S12 | Thanh workspace | bật trong Cài đặt → Editor | nhóm các tab | tên workspace, dấu sao | tài liệu (help 11.3) |
| S13 | Ghép ảnh | Ctrl+H | nhiều ảnh thành một ảnh | chưa rõ | tài liệu (chỉ tên chức năng) |
| S14 | Gộp PDF | Ctrl+G | nhiều ảnh thành một PDF | chưa rõ | tài liệu (chỉ tên chức năng) |
| S15 | In | Ctrl+P | in toàn bộ hoặc phần được chọn | chưa rõ | tài liệu (chỉ tên chức năng) |
| S16 | Lưu | Ctrl+S, Shift+S | lưu ảnh hoặc phần được chọn | định dạng, tùy chọn | tài liệu (danh sách định dạng) |
| S17 | File gần đây | Alt+1…9, Alt+A | mở lại file | danh sách | tài liệu (help 11.3) |

## Flows

```
F01 Chú thích một ảnh rồi lưu
    S01 -> (D) S03 -> vẽ -> Ctrl+S -> S16
    happy path clicks: 5 (bấm Draw, chọn công cụ, vẽ, Ctrl+S, xác nhận lưu)
    edge: đóng khi còn thay đổi chưa lưu
F02 Làm mờ hoặc spotlight một vùng
    S01 (chọn chế độ, kéo vùng) -> B hoặc O
    happy path clicks: 3
    edge: bấm B hoặc O khi chưa có vùng chọn
F03 Cắt ảnh theo vùng chọn
    S01 (kéo vùng) -> X / Enter / double-click
    edge: Ctrl+D để bỏ chọn
F04 Caption và viền
    S01 -> T -> S04 -> OK -> G -> S05 -> OK
F05 Nhiều ảnh thành một PDF hoặc một ảnh
    S11 (mở các tab) -> Ctrl+G -> S14  |  Ctrl+H -> S13
F06 In
    S01 (chọn phần cần in hoặc không chọn) -> Ctrl+P -> S15
edge: ảnh lớn hơn giới hạn kích thước; mở file không đọc được
```

## Components

| component | variants | states | used on |
| --- | --- | --- | --- |
| Nút thanh công cụ | đơn, có thả xuống | thường, hover, vô hiệu | S01 |
| Menu | thường, có flyout | | S01 |
| Thanh tùy chọn của công cụ | ô màu kèm bàn màu, ô số, ô đánh dấu, danh sách | | S03 |
| Tay nắm của vùng chọn và đối tượng | góc, cạnh, điểm điều khiển | | S01, S03 |
| Menu chuột phải | trên vùng chọn (cắt, chép, crop, xóa); trên tab và ảnh ("Send to Workspace") | | S01, S11 |
| Hộp thoại có xem trước | Caption, Edge, Resize, Ghép ảnh, PDF | | S04, S05, S06, S13, S14 |
| Tab | thường, có thay đổi chưa lưu | | S11 |
| Tên workspace | thường, có tab (sao đen), có tab chưa lưu (sao đỏ) | | S12 |
| Thanh trạng thái | phần trăm thu phóng | | S01 |

## Inferred data model

```
ImageTab     bitmap, width, height, zoom, filePath, dirty, selection(s),
             drawObjects[], caption?, edge?, watermark?, history
             evidence: S01, S11, help ("tabs", "unsaved tabs")
             confidence: medium
Selection    mode (rectangle và các chế độ khác), geometry, multiple
             evidence: S02, help ("multiple selections")
             confidence: medium; danh sách chế độ: guess
DrawObject   kind, geometry/points, tail points,
             text (value, font, size, style, align, lineSpacing),
             style (color, width, background, border, opacity,
                    shadow{x,y,blur,darkness}, blur, arrow, corners), zOrder
             evidence: S03, tutorial 6.9, imagingtips
             confidence: medium
Caption      text, position (above|below), borderColor, borderSize,
             background, font, fontColor, alignment
             evidence: S04
             confidence: medium
EdgeEffect   type (torn|fade|frame|shadow), params
             evidence: S05 (tên hiệu ứng); params: guess
Adjustment   kind (brightness/contrast, lighting, saturation/hue, ...), amount,
             target (whole|selection)
             evidence: S09, S10
             confidence: danh sách kind là guess
Resize       width, height, unit (px|%|...), keepAspect, resampleFilter
             evidence: S06; các trường: guess
Workspace    name, defaultFolder, tabs[]
             evidence: S12, help "Workspaces"
             confidence: high
RecentFiles  danh sách đường dẫn có thứ tự
             evidence: S17
```

Relationships: Workspace 1-n ImageTab; ImageTab 1-n Selection; ImageTab 1-n DrawObject; ImageTab 0-1 Caption; ImageTab 0-1 EdgeEffect.

Đối chiếu với mô hình hiện có của OpenScreen (để dùng ở bước plan): `EditorDocument {id, dataUrl, width, height, annotations}` và `Annotation` với các loại `pen|rectangle|arrow|text|image|blur|redact`, trong `src/components/screenshot/editorDocument.ts`.

## Feature matrix

See `features.csv`. Must: 66, should: 21, could: 7, skip: 11 (105 dòng).

Cột `clone`: `no` 69 (chưa có), `partial` 18 (OpenScreen đã có một phần, ghi trong `notes`), `yes` 7 (đã có), `skip` 11.

## Chưa đối chiếu được (cần bản FastStone có giấy phép)

- Danh sách chế độ chọn (S02).
- Danh mục công cụ trong nút Draw của bản 11.3 và thanh tùy chọn của từng công cụ (S03).
- Nội dung menu File, Edit, Color, Effect của bản 11.3 (S08–S10).
- Hộp thoại Paint, Ghép ảnh, Gộp PDF, In và tùy chọn lưu theo từng định dạng (S07, S13–S16).
- Tham số của torn edge, fade edge, frame, drop shadow (S05).

Cách lập: người dùng cấp bản đã đăng ký hoặc tự mở trình edit; chụp lần lượt S02–S17; cập nhật bảng này và `features.csv`; sau đó mới chốt plan.

## Out of scope (cannot or should not be cloned)

- Định dạng FSC: định dạng riêng của FastStone.
- Biểu tượng, hình vẽ, nhãn giao diện, file `Draw.db`: tài sản có bản quyền.
- OneNote, Word, Excel, PowerPoint, email, FTP, máy scan: tích hợp với hệ điều hành và dịch vụ ngoài, không thuộc edit ảnh.
- Capture panel, phím nóng, các tiện ích màn hình, ghi màn hình.

## Size

Screens 17, flows 6, entities 8.

Hard parts:

- Chữ chạy theo đường cong và callout có đuôi.
- Vùng chọn hình dạng bất kỳ: di chuyển và sao chép pixel, nhiều vùng chọn cùng lúc.
- Hiệu ứng torn edge và fade edge.
- Chỉnh màu và hiệu ứng trên ảnh lớn.
- Đổi cả mô hình dữ liệu lẫn giao diện của trình edit hiện có; các test hiện có phải viết lại.
- Ghép ảnh, gộp PDF, in.
- Phím tắt một ký tự không được kích hoạt khi đang nhập chữ.

Size: L cho nhóm must và should; có thể thành XL nếu làm cả nhóm could trong một đợt. Đề xuất chia thành nhiều đợt ở bước plan (quy định mỗi PR dưới 400 dòng thay đổi).
