#!/usr/bin/env python3
"""spec_gate — cổng spec-driven của quy trình chuẩn INSTRATECH.

Branch tính năng (feat/...) chỉ được sửa code khi specs/<khoá>/spec.md và plan.md
đã tồn tại và đã có người duyệt. <khoá> = mã ticket ở đầu tên branch (INS-142),
không có mã thì là phần tên sau "feat/".

Dùng ở ba nơi, cùng một file (chỉ cần Python, không cần cài gì thêm):
  git pre-commit : python .ins/spec_gate.py --staged
  hook của agent : python .ins/spec_gate.py --hook      (đọc JSON tool call từ stdin;
                   Claude Code, zcode, Codex — nhận cả file_path lẫn nội dung apply_patch)
  CI trên PR     : python .ins/spec_gate.py --strict --branch <head> --diff-base origin/<base>

Mã thoát: 0 = qua; 1 = chặn; 2 = chặn ở chế độ --hook (quy ước của Claude Code).
Tắt tạm cho hotfix đã được duyệt: đặt biến môi trường INS_GATE=off (CI --strict bỏ qua biến này).
File này do `ins-onboard repo` sinh; sửa ở nguồn ins-onboard, đừng sửa bản trong repo.
"""
import argparse
import json
import os
import re
import subprocess
import sys

ENFORCED_TYPES = {"feat", "feature"}
EXEMPT_TYPES = {"fix", "hotfix", "chore", "docs", "refactor", "test", "perf", "ci", "build",
                "rule", "skill"}
PROTECTED = {"main", "master"}
PASS_BRANCH = re.compile(r"^(deploy|release)/")
TICKET = re.compile(r"^([A-Za-z][A-Za-z0-9]*-\d+)")
EXEMPT_PREFIXES = ("specs/", ".ins/", ".beads", ".serena/", ".claude/", ".codex/", ".agents/",
                   ".cursor/", ".opencode/", ".zcode/", ".gemini/", ".factory/", ".vscode/",
                   ".gitea/", ".github/", "docs/")
EXEMPT_NAMES = {".gitignore", ".gitattributes", ".editorconfig"}
APPROVAL = re.compile(r"^\s*[-*]?\s*([^:]+):\s*(.*?)\s*[—–-]+\s*ngày duyệt\s*:\s*(.*?)\s*$",
                      re.IGNORECASE)
PATCH_FILE = re.compile(r"^\*\*\* (?:Update|Add|Delete) File: (.+?)\s*$", re.MULTILINE)
CRITERION = re.compile(r"^\s*[-*]\s*\[[ xX]\]\s+(\S.*)$")


def git(root, *args):
    try:
        r = subprocess.run(["git", "-C", root] + list(args), stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL)
    except OSError:
        return ""
    return r.stdout.decode("utf-8", "replace").strip() if r.returncode == 0 else ""


def read(path):
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


def is_exempt(rel):
    rel = rel.replace("\\", "/")
    while rel.startswith("./"):
        rel = rel[2:]
    base = rel.rsplit("/", 1)[-1]
    return (rel.startswith(EXEMPT_PREFIXES) or base in EXEMPT_NAMES
            or base.lower().endswith(".md"))


def parse_branch(branch):
    """-> (loại, khoá spec). Loại rỗng nếu branch không theo dạng <loại>/<tên>."""
    if "/" not in branch:
        return "", ""
    kind, rest = branch.split("/", 1)
    m = TICKET.match(rest)
    return kind.lower(), (m.group(1) if m else rest.replace("/", "-"))


def _filled(s):
    s = s.strip()
    return bool(s) and "<" not in s and ">" not in s and s.strip(". ") != ""


def approved(text):
    for line in text.splitlines():
        m = APPROVAL.match(line)
        if m and _filled(m.group(2)) and _filled(m.group(3)):
            return True
    return False


def has_criterion(text):
    for line in text.splitlines():
        m = CRITERION.match(line)
        if m and "<" not in m.group(1):
            return True
    return False


def check_spec(root, key):
    d = os.path.join(root, "specs", key)
    rel = "specs/%s" % key
    problems = []
    spec = read(os.path.join(d, "spec.md"))
    plan = read(os.path.join(d, "plan.md"))
    if not spec:
        problems.append("thiếu %s/spec.md (chép từ specs/_template/spec.md)" % rel)
    else:
        if not has_criterion(spec):
            problems.append("%s/spec.md chưa có tiêu chí chấp nhận nào dạng '- [ ] ...'" % rel)
        if not approved(spec):
            problems.append("%s/spec.md chưa được duyệt (dòng '... — ngày duyệt: ...' còn trống)" % rel)
    if not plan:
        problems.append("thiếu %s/plan.md (viết sau khi spec được duyệt)" % rel)
    elif not approved(plan):
        problems.append("%s/plan.md chưa được duyệt (dòng '... — ngày duyệt: ...' còn trống)" % rel)
    return problems


def evaluate(root, branch, files, strict=False, local_edit=False):
    """files: danh sách đường dẫn tương đối bị đổi, hoặc None nếu không biết.
    -> (qua?, [thông báo])"""
    if not strict and os.environ.get("INS_GATE", "").lower() == "off":
        return True, ["INS_GATE=off — cổng spec bị tắt cho lần này (CI vẫn kiểm)."]
    if files is not None:
        code = [f for f in files if not is_exempt(f)]
        if not code:
            return True, ["chỉ đổi spec/tài liệu/cấu hình agent — không cần cổng."]
    if not branch:
        return (not strict), ["không xác định được branch (detached HEAD)."]
    if branch in PROTECTED:
        if local_edit:
            return False, ["đang ở branch '%s': không sửa code trực tiếp ở đây." % branch,
                           "Tạo branch trước: feat/<mã-ticket>-<mô-tả> (tính năng) "
                           "hoặc fix/<mã-ticket>-<mô-tả> (sửa lỗi)."]
        return True, ["branch '%s' — không kiểm (đã qua PR)." % branch]
    if PASS_BRANCH.match(branch):
        return True, ["branch '%s' — không thuộc phạm vi cổng spec." % branch]
    kind, key = parse_branch(branch)
    if kind in ENFORCED_TYPES:
        problems = check_spec(root, key)
        if problems:
            return False, (["branch tính năng '%s' chưa đủ điều kiện sửa code:" % branch]
                           + ["  - " + p for p in problems]
                           + ["Làm theo thứ tự: viết spec → người duyệt → viết plan → người duyệt → mới sửa code.",
                              "Agent không tự điền dòng duyệt; chỉ ghi khi người dùng nói rõ là duyệt."])
        return True, ["spec và plan của '%s' đã duyệt." % key]
    if kind in EXEMPT_TYPES:
        return True, ["branch loại '%s' — không bắt buộc spec." % kind]
    msg = ("branch '%s' không theo quy ước <loại>/<mã-ticket>-<mô-tả> "
           "(feat, fix, chore, docs, refactor, test)." % branch)
    return (not strict), [msg]


def _strings(v):
    if isinstance(v, str):
        yield v
    elif isinstance(v, dict):
        for x in v.values():
            for s in _strings(x):
                yield s
    elif isinstance(v, list):
        for x in v:
            for s in _strings(x):
                yield s


def current_branch(root):
    b = git(root, "symbolic-ref", "--short", "-q", "HEAD")
    return b or os.environ.get("GITHUB_HEAD_REF", "")


def main(argv=None):
    ap = argparse.ArgumentParser(prog="spec_gate", description="Cổng spec-driven")
    ap.add_argument("path", nargs="?", default=".", help="Thư mục trong repo (mặc định: hiện tại)")
    ap.add_argument("--staged", action="store_true", help="Kiểm các file đã git add (pre-commit)")
    ap.add_argument("--hook", action="store_true", help="Hook của agent: đọc JSON tool call từ stdin")
    ap.add_argument("--strict", action="store_true", help="CI: branch sai quy ước cũng bị chặn")
    ap.add_argument("--branch", default=None, help="Tên branch (CI truyền head ref)")
    ap.add_argument("--diff-base", default=None, help="CI: so với ref này để lấy danh sách file đổi")
    args = ap.parse_args(argv)
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8", errors="replace")
        except Exception:
            pass

    start = os.path.abspath(args.path)
    files = None
    if args.hook:
        try:
            payload = json.loads(sys.stdin.buffer.read().decode("utf-8", "replace") or "{}")
        except ValueError:
            return 0                      # không đọc được thì không chặn nhầm
        ti = payload.get("tool_input") or {}
        base = (payload.get("cwd") or os.environ.get("ZCODE_PROJECT_DIR")
                or os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd())
        targets = [ti[k] for k in ("file_path", "notebook_path")
                   if isinstance(ti, dict) and isinstance(ti.get(k), str) and ti[k]]
        # Công cụ kiểu apply_patch (Codex, zcode ApplyPatch): đường dẫn nằm trong nội dung patch
        for s in _strings(ti):
            targets += PATCH_FILE.findall(s)
        if not targets:
            return 0                      # không phải thao tác sửa file
        targets = [os.path.abspath(os.path.join(base, x)) for x in targets]
        start = os.path.dirname(targets[0])
        while start and not os.path.isdir(start):
            parent = os.path.dirname(start)
            if parent == start:
                break
            start = parent
    root = git(start, "rev-parse", "--show-toplevel")
    if not root:
        return 0                          # ngoài git repo: không thuộc phạm vi
    root = os.path.normpath(root)
    if args.hook:
        files = []
        for x in targets:
            try:
                rel = os.path.relpath(x, root)
            except ValueError:
                continue
            if not rel.startswith(".."):
                files.append(rel)
        if not files:
            return 0
    elif args.staged:
        files = [f for f in git(root, "diff", "--cached", "--name-only").splitlines() if f]
    elif args.diff_base:
        out = git(root, "diff", "--name-only", args.diff_base + "...HEAD")
        files = [f for f in out.splitlines() if f] or None

    branch = args.branch if args.branch is not None else current_branch(root)
    ok, msgs = evaluate(root, branch, files, strict=args.strict,
                        local_edit=(args.hook or args.staged))
    out = sys.stdout if ok else sys.stderr
    print(("[cổng spec] QUA: " if ok else "[cổng spec] CHẶN: ") + msgs[0], file=out)
    for m in msgs[1:]:
        print("  " + m if not m.startswith("  ") else m, file=out)
    if ok:
        return 0
    return 2 if args.hook else 1


if __name__ == "__main__":
    sys.exit(main())
