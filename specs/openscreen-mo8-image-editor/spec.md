# Spec — openscreen-mo8-image-editor: Trình chỉnh ảnh đầy đủ theo FastStone Capture 11.3

## Bối cảnh
- Trình edit ảnh của OpenScreen (`src/components/screenshot`) hiện rất cơ bản: 7 loại chú thích (bút, khung chữ nhật, mũi tên thẳng, chữ, ảnh chèn, làm mờ/khảm, che), cắt ảnh, xoay 90°, sao chép vào clipboard, hoàn tác/tái làm. Thu phóng chỉ tự vừa khung, không kéo xem.
- Chưa có: đổi kích thước, lật, xoay góc tùy ý, chỉnh màu, hiệu ứng, viền/khung/bóng đổ, caption, watermark, vùng chọn nhiều dạng, cắt/dán, nhiều ảnh theo tab, ghép ảnh, gộp PDF, in ảnh.
- Người dùng muốn có trọn bộ chức năng edit ảnh của trình edit FastStone Capture 11.3 ngay trong OpenScreen.
- Phạm vi và mô hình giao diện do người dùng chọn ngày 07/12/2026:
  - Lấy cả bốn nhóm ngoài phần lõi: nhiều ảnh theo tab, ghép ảnh và gộp PDF, in ảnh, workspace (nhóm tab).
  - Dựng trình edit theo mô hình FastStone: một thanh công cụ với các nút thả xuống và các menu File, Edit, Color, Effect; giao diện vẽ theo thiết kế của OpenScreen. Bảng inspector hiện tại được thay bằng thanh tùy chọn của công cụ đang chọn.
- Danh mục công cụ chính xác của bản 11.3 **chưa đối chiếu được trên app thật**: bản trên máy người dùng là dùng thử đã hết hạn và thoát khi đóng hộp thoại nhắc. Spec này dựa trên help chính hãng đi kèm phần mềm và trang sản phẩm; chi tiết chưa xác nhận được ghi rõ là "chờ đối chiếu app thật" (xem `recon.md`).
- Ràng buộc: giấy phép FastStone cấm decompile và reverse engineering. Chỉ tái tạo hành vi và cách thao tác; không lấy biểu tượng, hình vẽ, chuỗi giao diện hay file dữ liệu của FastStone.

## Yêu cầu
- Hệ thống phải cung cấp trình edit ảnh trong cửa sổ của OpenScreen, làm việc trên Windows, macOS và Linux.
- **Mô hình giao diện**: một thanh công cụ (Lưu, chế độ chọn, thu nhỏ, phóng to, phần trăm thu phóng, Draw, Caption, Edge, Resize, Paint), các menu File, Edit, Color, Effect, thanh tùy chọn của công cụ đang chọn và thanh trạng thái. Phím tắt theo FastStone (D, G, T, B, O, X, Enter, Ctrl+D, 0–9, Z, +, −, Ctrl+S, Ctrl+R, Ctrl+P, Ctrl+G, Ctrl+H…); trên macOS dùng Cmd cho các tổ hợp Ctrl. Phím hiện có của OpenScreen trùng với FastStone mà nghĩa khác thì theo FastStone.
- **Vùng chọn**: nhiều chế độ chọn; nhiều vùng chọn cùng lúc; di chuyển vùng chọn bằng phím; di chuyển phần ảnh được chọn, di chuyển bản sao, di chuyển khung chọn; cắt ảnh theo vùng chọn; cắt/sao chép/dán; chọn tất cả; xóa và tô màu vùng chọn; lưu phần được chọn; áp dụng chỉnh sửa chỉ lên vùng chọn.
- **Chú thích (Draw)**: đủ các loại đối tượng trong ma trận (`features.csv`, nhóm draw) với thanh thuộc tính: màu, độ rộng nét, nền, viền, độ đậm, đổ bóng, làm mờ mép, kiểu đầu mũi tên, bo góc. Đối tượng chỉnh sửa lại được cho tới khi xuất ảnh.
- **Biến đổi ảnh**: cắt, đổi kích thước, xoay 90°/180°/270°, lật ngang/dọc, xoay góc tùy ý, đổi kích thước canvas.
- **Màu và hiệu ứng**: sáng tối/tương phản, ánh sáng, bão hòa/sắc độ, làm nét, làm mờ, âm bản, thang xám/sepia, đếm và giảm số màu, các hiệu ứng nghệ thuật.
- **Che và làm nổi**: làm mờ hoặc khảm một vùng, spotlight một vùng, làm nền trong suốt.
- **Trang trí**: caption, hiệu ứng viền (torn edge, fade edge, khung, bóng đổ), watermark chữ và watermark ảnh.
- **Paint**: cửa sổ vẽ cơ bản (bút, tẩy, tô, hình, chữ, bảng màu).
- **Nhiều ảnh và workspace**: tab cho nhiều ảnh, chỉ báo chưa lưu, lưu tất cả, file gần đây; workspace với tên và thư mục mặc định, chuyển, di chuyển và sao chép tab giữa các workspace.
- **Xuất**: lưu với định dạng và tùy chọn (mọi biểu tượng do OpenScreen tự có); ghép nhiều ảnh thành một ảnh; gộp nhiều ảnh thành một file PDF; in toàn bộ hoặc phần được chọn kèm xem trước; sao chép vào clipboard.
- **Lịch sử**: mọi thao tác của trình edit đều hoàn tác và làm lại được.
- **Giữ lại tính năng hiện có của OpenScreen**: chú thích đỏ (che), chèn ảnh, nhận dạng chữ (OCR) phủ lên ảnh để bôi chọn và không bị xuất vào file, đường dẫn snaps khi kéo.
- Toàn bộ nhãn giao diện của trình edit phải có trong 16 ngôn ngữ hiện có của OpenScreen.

## Tiêu chí chấp nhận (kiểm chứng được)
Mỗi mục ghi "(chờ đối chiếu app thật)" chỉ chốt danh sách cụ thể sau khi lập được danh mục lệnh từ bản FastStone 11.3 có giấy phép.

### Mô hình giao diện và phím tắt
- [ ] Cho một ảnh đang mở, khi nhìn thanh công cụ, thì có đủ các nút Lưu, chế độ chọn (thả xuống), thu nhỏ, phóng to, phần trăm thu phóng (thả xuống), Draw (thả xuống), Caption, Edge, Resize, Paint và các menu File, Edit, Color, Effect.
- [ ] Cho con trỏ không nằm trong ô nhập chữ, khi nhấn D, G, T, B, O, thì trình edit mở tương ứng Draw, Edge, Caption, làm mờ vùng đang chọn, spotlight vùng đang chọn; khi có vùng chọn mà nhấn X hoặc Enter, thì ảnh được cắt theo vùng chọn; khi nhấn Ctrl+D, thì vùng chọn bị bỏ.
- [ ] Cho con trỏ đang trong ô nhập văn bản của công cụ, khi gõ các chữ cái D, G, T, B, O, X, thì chữ được nhập vào ô và không công cụ nào bị kích hoạt.
- [ ] Khi mở bất kỳ menu, nút thả xuống hay hộp thoại nào của trình edit, thì nhãn hiển thị bằng ngôn ngữ đang chọn của OpenScreen và `npm run i18n:check` qua.
- [ ] Cho mã nguồn sau khi triển khai, khi tìm tên file và dòng chữ đặc trưng của FastStone (FSLogo, FSCapture, FastStone), thì không có kết quả trong `src/`, `electron/`, `public/`.

### Vùng chọn
- [ ] Cho một vùng chọn, khi nhấn phím mũi tên, thì vùng chọn dịch đúng 1 px theo hướng đó; khi giữ Shift và nhấn phím mũi tên, thì kích thước vùng chọn đổi đúng 1 px.
- [ ] Cho vùng chọn có ảnh bên trong, khi kéo bằng chuột trái, thì phần ảnh được chọn di chuyển theo; khi giữ Ctrl và kéo, thì một bản sao di chuyển còn phần ảnh gốc giữ nguyên; khi giữ Alt và kéo, thì chỉ khung chọn di chuyển còn ảnh giữ nguyên.
- [ ] Khi giữ Shift và kéo thêm một vùng chọn mới, thì có nhiều vùng chọn cùng lúc và các lệnh cắt ảnh, xóa, tô màu, làm mờ, spotlight áp dụng cho tất cả các vùng.
- [ ] Cho một vùng chọn, khi nhấn Ctrl+X hoặc Ctrl+C, thì phần ảnh trong vùng chọn bị cắt hoặc được sao chép; khi nhấn Ctrl+V, thì ảnh trong clipboard được dán thành một vùng chọn mới.
- [ ] Với lệnh chọn tất cả, xóa vùng chọn và tô màu vùng chọn, khi thực hiện, thì kết quả trên ảnh đúng với lệnh và hoàn tác được.
- [ ] Cho một vùng chọn, khi nhấn Shift+S, thì file được lưu chỉ chứa phần ảnh trong vùng chọn.
- [ ] Khi mở nút thả xuống chế độ chọn (chờ đối chiếu app thật), thì có đủ các chế độ trong danh mục đã được người dùng xác nhận.

### Thu phóng và di chuyển
- [ ] Khi nhấn 0, thì ảnh vừa khít cửa sổ; khi nhấn 1, Space hoặc /, thì ảnh hiển thị 100%; khi nhấn 2 tới 9, thì ảnh hiển thị 200% tới 900%; khi có vùng chọn mà nhấn Z, thì vùng chọn vừa khít cửa sổ; khi nhấn + hoặc −, thì ảnh phóng to hoặc thu nhỏ một mức.
- [ ] Khi kéo bằng chuột phải trên ảnh, thì ảnh được kéo theo; khi cuộn con lăn, thì hành vi (cuộn hoặc thu phóng) đúng với thiết lập trong Cài đặt.

### Chú thích (Draw)
- [ ] Khi tạo một đối tượng bằng công cụ Draw, thì đối tượng hiện trên ảnh và vẫn chọn, sửa, xóa được cho tới khi xuất ảnh.
- [ ] Khi mở nút Draw (chờ đối chiếu app thật), thì có đủ các loại đối tượng mức must trong `features.csv`: hộp chữ (vuông, bo góc, oval), callout có đuôi, mũi tên thẳng, mũi tên cong, đường thẳng, bút chì, khung chữ nhật (viền, đặc), ellip (viền, đặc), highlighter khung, highlighter nét, số thứ tự, con dấu số/chữ, chèn ảnh, watermark chữ, watermark ảnh.
- [ ] Cho một đối tượng đang chọn, khi đổi màu, độ rộng nét, nền, viền, độ đậm, đổ bóng (lệch ngang, lệch dọc, độ mờ, độ tối), bo góc, kiểu đầu mũi tên, độ làm mờ mép trong thanh tùy chọn, thì đối tượng đổi ngay và giá trị mới được dùng cho đối tượng tạo tiếp theo.
- [ ] Cho hộp chữ, khi nhập nhiều dòng và đổi font, cỡ chữ, đậm, nghiêng, gạch chân, canh lề, khoảng cách dòng, thì hộp tự co theo nội dung và không cắt chữ.
- [ ] Cho một callout, khi kéo đầu đuôi, thì đuôi chuyển tới đúng vị trí được kéo.
- [ ] Cho mũi tên cong, khi kéo các điểm điều khiển, thì độ cong và đầu mũi tên đổi theo.
- [ ] Khi tạo liên tiếp nhiều số thứ tự, thì số tự tăng 1, 2, 3… và có lệnh đặt lại số bắt đầu.
- [ ] Cho hai đối tượng chồng nhau, khi dùng Bring to front hoặc Send to back, thì thứ tự lớp đổi tương ứng.

### Biến đổi ảnh
- [ ] Khi mở Resize (Ctrl+R), nhập kích thước theo px hoặc %, bật giữ tỉ lệ và xác nhận, thì ảnh và các chú thích có kích thước đúng và tỉ lệ được giữ.
- [ ] Khi chọn xoay 90°, 180°, 270°, lật ngang hoặc lật dọc, thì ảnh và chú thích xoay, lật đúng chiều và không bị méo.
- [ ] Khi xoay một góc tùy ý, thì ảnh kết quả chứa trọn ảnh đã xoay, không bị cắt mất góc.

### Màu và hiệu ứng
- [ ] Khi chọn một mục trong menu Color (chờ đối chiếu app thật) và chỉnh thông số, thì ảnh đổi theo ngay trong khi chỉnh và có thể hoàn tác.
- [ ] Khi chọn làm nét, làm mờ, âm bản, thang xám hoặc sepia, thì hiệu quả áp dụng đúng cho toàn ảnh hoặc cho từng vùng chọn và hoàn tác được.
- [ ] Khi chọn đếm màu, thì trình edit báo đúng số màu của ảnh; khi chọn giảm số màu, thì ảnh còn đúng số màu đã chọn.
- [ ] Mỗi hiệu ứng trong nhóm could của `features.csv` (vẽ dầu, phác thảo, phản chiếu) khi được làm, thì phải có trong menu Effect và hoàn tác được.

### Che, làm nổi, nền trong suốt
- [ ] Cho một vùng chọn, khi nhấn B, thì vùng đó bị làm mờ hoặc khảm theo chế độ và mức độ đã chọn, phần ảnh còn lại không đổi.
- [ ] Cho một vùng chọn, khi nhấn O, thì vùng chọn giữ rõ còn phần còn lại bị làm tối hoặc mờ theo mức đã chọn.
- [ ] Khi chọn làm nền trong suốt (Ctrl+T), chọn màu nền, ngưỡng và bật chống răng cưa, thì các pixel nền trong ngưỡng trở thành trong suốt và file PNG lưu ra giữ được độ trong suốt.

### Caption, viền, watermark
- [ ] Khi chọn Caption (T), nhập chữ, chọn vị trí trên hoặc dưới ảnh, màu viền, cỡ viền, font, màu chữ, canh lề và xác nhận, thì caption xuất hiện đúng vị trí, sửa lại được và hoàn tác được.
- [ ] Khi chọn Edge (G), chọn torn edge, fade edge, khung hoặc bóng đổ với thông số tùy chỉnh, thì xem được trước, áp dụng đúng và hoàn tác được.
- [ ] Khi chọn watermark chữ hoặc ảnh, chọn vị trí và độ đậm, thì watermark hiện đúng và vẫn sửa được cho tới khi xuất ảnh.

### Nhiều ảnh và workspace
- [ ] Cho từ hai ảnh đang mở, khi nhấn Alt+← hoặc Alt+→, thì chuyển về tab trước hoặc tab sau; khi nhấn Alt+Home hoặc Alt+End, thì tới tab đầu hoặc tab cuối; khi nhấn Tab, thì vòng qua các tab.
- [ ] Khi nhấn Q, thì một ảnh chụp mới mở trong tab mới; khi đóng một tab có thay đổi chưa lưu, thì có hộp thoại hỏi lưu.
- [ ] Khi nhấn Ctrl+Shift+S, thì mọi tab có thay đổi được lưu.
- [ ] Khi bật workspace trong Cài đặt, đặt tên và thư mục mặc định, thì chuyển workspace bằng click, Ctrl+<số>, Ctrl+←/→ và Ctrl+Tab được.
- [ ] Cho một tab, khi kéo tên tab thả lên tên workspace khác, hoặc dùng menu chuột phải "Send to Workspace", thì tab chuyển sang workspace đó; khi giữ Ctrl khi làm vậy, thì tab được sao chép.
- [ ] Khi tên workspace có tab chưa lưu, thì có chỉ báo khác với workspace chỉ có tab đã lưu.

### Ghép ảnh, gộp PDF, in ấn
- [ ] Khi chọn ghép ảnh (Ctrl+H), chọn các ảnh và bố cục ngang hoặc dọc, thì một ảnh mới chứa đúng các ảnh theo bố cục mở trong tab mới.
- [ ] Khi chọn gộp PDF (Ctrl+G), chọn các ảnh và thứ tự, thì file PDF tạo ra có đúng số trang, mỗi trang một ảnh theo thứ tự đã chọn.
- [ ] Khi chọn in (Ctrl+P), thì có trang xem trước của toàn ảnh hoặc phần được chọn và gọi được hộp thoại in của hệ thống.

### Lưu, mở và lịch sử
- [ ] Khi lưu ảnh (Ctrl+S), chọn PNG hoặc JPEG và chỉnh chất lượng với JPEG, thì file có độ phân giải gốc của ảnh, không chứa thanh công cụ, khung chọn, tay nắm hay lớp OCR.
- [ ] Khi mở và lưu file PNG, JPEG, WEBP, thì giữ được nội dung ảnh; với PNG giữ được độ trong suốt.
- [ ] Cho bất kỳ thao tác nào của trình edit, khi nhấn Ctrl+Z, thì thao tác gần nhất được hoàn tác; khi nhấn Ctrl+Shift+Z hoặc Ctrl+Y, thì được làm lại.
- [ ] Với ảnh lớn hơn giới hạn hiện có (64 MB, 40 MP, 16384 px), khi mở, thì báo lỗi rõ ràng thay vì treo.

### Tương thích và chất lượng
- [ ] Cho các tính năng giữ lại (che, chèn ảnh, bôi chọn chữ OCR, đường dẫn snaps), khi dùng trên trình edit mới, thì vẫn chạy đúng và không bị xuất lớp OCR vào file.
- [ ] Khi chạy `npm run test`, `npx tsc --noEmit`, `npx tsc -p tsconfig.test.json --noEmit`, `npm run lint` và `npm run i18n:check`, thì tất cả qua.
- [ ] Với danh mục lệnh của trình edit FastStone 11.3 lập từ bản có giấy phép, khi rà từng lệnh, thì mỗi lệnh hoặc có trong OpenScreen với cùng hành vi, hoặc nằm trong mục "Không làm", hoặc được ghi là chưa làm kèm mức ưu tiên trong `features.csv` và người duyệt chấp nhận.
- [ ] Tài liệu `docs/engineering/screenshot-editor.md` mô tả đúng trình edit mới.

## Không làm trong phạm vi này
- Chụp màn hình (thanh Capture Panel, phím nóng, các chế độ chụp, chụp cuộn, hẹn giờ chụp): OpenScreen đã có phần chụp riêng.
- Ghi màn hình và trình edit video của FastStone.
- Công cụ tiện ích ngoài edit ảnh: thước, kính lúp, chọn màu, tâm ngắm, tập trung, ghim ảnh lên màn hình.
- Xuất ra OneNote, Word, Excel, PowerPoint, email, máy chủ FTP.
- Lấy ảnh từ máy scan.
- Định dạng FSC (định dạng riêng của FastStone).
- Chỉnh bằng trình edit ngoài (phím E) và in hàng loạt nhiều ảnh: chưa rõ có cần không; người duyệt có thể chuyển sang phạm vi.
- Mọi tài nguyên của FastStone: biểu tượng, hình vẽ, nhãn giao diện, file dữ liệu.

## Người duyệt
- Nghiệp vụ: huanld — ngày duyệt: 07/12/2026
