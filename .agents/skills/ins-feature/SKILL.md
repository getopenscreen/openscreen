---
name: ins-feature
description: Phát triển một tính năng theo quy trình spec-driven chuẩn của INSTRATECH, từ yêu cầu đến PR. Dùng skill này mỗi khi người dùng yêu cầu thêm, làm, xây, phát triển, implement một tính năng, chức năng, màn hình, endpoint, báo cáo hay module mới ("thêm tính năng X", "làm chức năng Y", "build feature Z", "viết API cho ...", "bổ sung màn hình ..."), kể cả khi họ không nhắc tới spec hay quy trình và kể cả khi việc có vẻ nhỏ. Không dùng cho sửa lỗi, đổi tên, dọn code hay sửa tài liệu.
---

# ins-feature

Một yêu cầu tính năng đi qua: branch → spec → **người duyệt** → plan → **người duyệt** → task → code → tự kiểm → PR. Repo có cổng spec (`.ins/spec_gate.py`) chạy ở git pre-commit và CI: trên branch `feat/...`, code chỉ commit được khi spec và plan đã có người duyệt. Vì vậy viết code trước chỉ tốn công, cổng sẽ chặn lại.

Lý do của thứ tự này: sai ở spec sửa bằng một dòng, sai ở code sửa bằng một PR. Hai điểm dừng cho người duyệt là chỗ rẻ nhất để phát hiện hiểu sai yêu cầu.

## Trước khi bắt đầu

Nếu repo chưa có `.ins/spec_gate.py` hoặc `specs/_template/`, chạy skill `ins-init` (hoặc `ins-onboard repo`) trước.

Việc này có phải tính năng không? Sửa lỗi, refactor, tài liệu dùng branch `fix/`, `refactor/`, `docs/` và không cần spec. Nếu không chắc, hỏi người dùng một câu thay vì tự xếp loại để né cổng.

## Các bước

### 1. Branch

Hỏi mã ticket nếu người dùng chưa nêu; không có ticket thì dùng một tên ngắn. Tạo branch từ `main` mới nhất: `feat/<mã-ticket>-<mô-tả-ngắn>`, ví dụ `feat/INS-142-order-cancel`. Khoá spec là mã ticket (`INS-142`), không có mã thì là phần tên sau `feat/`.

Nạp chuẩn: company-standards `get_rules("<owner/repo>")` và `get_skills("<mô tả tính năng>")`. Nếu agent không có MCP này, đọc phần rule trong `AGENTS.md` và nói rõ là chưa lấy được chuẩn từ server.

### 2. Spec

Chép `specs/_template/spec.md` thành `specs/<khoá>/spec.md` và điền: bối cảnh, yêu cầu, tiêu chí chấp nhận kiểm chứng được (dạng `- [ ] Cho ..., khi ..., thì ...`), phạm vi không làm. Chưa bàn công nghệ.

Tìm hiểu hiện trạng trước khi viết: GitNexus `query` / `context` cho phần code liên quan, Outline cho tài liệu nghiệp vụ. Điều gì người dùng chưa nói mà spec cần thì hỏi, đừng đoán rồi viết thành yêu cầu.

**Dừng lại.** Đưa spec cho người dùng và hỏi họ có duyệt không. Chỉ khi họ nói rõ là duyệt mới điền dòng duyệt, bằng tên họ nêu và ngày hôm đó, ví dụ `- Nghiệp vụ: Nguyễn Văn A — ngày duyệt: 05/12/2026`. Tự điền dòng này khi chưa ai duyệt là làm giả điểm kiểm soát duy nhất mà máy không tự xác minh được; người review PR sẽ thấy và quy trình mất giá trị.

### 3. Plan

Viết `specs/<khoá>/plan.md` từ mẫu: cách tiếp cận, bảng thay đổi, schema/API, rule áp dụng, rủi ro, danh sách task. Với mỗi symbol định sửa, chạy GitNexus `impact` và ghi mức rủi ro cùng số nơi gọi vào bảng; mức HIGH hoặc CRITICAL phải kèm cách giảm rủi ro. Có skill `gitnexus-plan` thì dùng nó để dựng plan.

**Dừng lại** lần hai: xin duyệt plan, điền dòng duyệt theo cùng nguyên tắc. Thay đổi chạm auth, thanh toán hoặc migration cần hai người duyệt.

Commit spec và plan được ngay cả khi chưa duyệt (cổng không chặn file trong `specs/`), nên có thể đẩy lên để người khác đọc.

### 4. Task

Sau khi plan được duyệt, tạo task trong Beads: `bd create "<tên>" -t task`, nối phụ thuộc bằng `bd dep add <con> <cha>`. Mỗi task ghi file được đụng và test phải pass, đủ nhỏ để PR dưới 400 dòng.

### 5. Code

Mỗi task: `bd update <id> --claim` → viết test trước → sửa code (ưu tiên công cụ theo symbol của Serena; đổi tên dùng GitNexus `rename`) → chạy test → `bd close <id> --reason "..."`. Có skill `gitnexus-work` thì dùng nó cho bước này.

Plan hoá ra không khả thi: dừng, nói với người dùng chỗ nào sai, sửa plan và xin duyệt lại. Không lặng lẽ làm khác plan.

### 6. Tự kiểm và PR

1. Build và test.
2. GitNexus `detect_changes`: phạm vi thay đổi khớp bảng trong plan.
3. company-standards `check_compliance("<owner/repo>")` không còn lỗi `error`.
4. `python .ins/spec_gate.py` báo QUA.
5. Đối chiếu từng tiêu chí chấp nhận và đánh dấu `- [x]` những mục đã kiểm chứng.

Mở PR theo skill `pr-workflow`: tiêu đề `feat(<scope>): <mô tả>`, mô tả có What / Why / How / Risk và đường dẫn tới `specs/<khoá>/`. Không tự merge và không deploy.

## Khi cổng chặn

Thông báo `[cổng spec] CHẶN` liệt kê đúng thứ còn thiếu; làm bước đó. Đừng dùng `git commit --no-verify` hay `INS_GATE=off` để đi tiếp: biến đó dành cho hotfix đã được người có quyền đồng ý, và CI vẫn kiểm lại.

## Báo cáo cho người dùng

Sau mỗi điểm dừng, nói ngắn gọn đang ở bước nào, file nào vừa viết, và đang chờ họ quyết định gì.
