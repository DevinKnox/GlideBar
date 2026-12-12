#!/usr/bin/env python3
"""Generate Chinese GitHub Release notes from CHANGELOG.md (with git fallback)."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path


def run_git(args: list[str], cwd: Path) -> str:
    try:
        res = subprocess.run(
            ["git", *args],
            cwd=str(cwd),
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        return res.stdout.strip()
    except Exception:
        return ""


def find_previous_tag(tag: str, cwd: Path) -> str | None:
    # Prefer git describe on tag^ when tag exists locally
    prev = run_git(["describe", "--tags", "--abbrev=0", f"{tag}^"], cwd)
    if prev and prev != tag:
        return prev
    tags = [
        line.strip()
        for line in run_git(["tag", "--sort=-v:refname"], cwd).splitlines()
        if line.strip()
    ]
    for candidate in tags:
        if candidate != tag:
            return candidate
    return None


def extract_changelog_section(changelog_path: Path, tag: str) -> str | None:
    if not changelog_path.is_file():
        return None
    text = changelog_path.read_text(encoding="utf-8-sig")
    bare = tag.lstrip("vV")
    patterns = [
        rf"^##\s+\[v?{re.escape(bare)}\](?:\s*-\s*.*)?\s*$",
        rf"^##\s+v?{re.escape(bare)}(?:\s*-\s*.*)?\s*$",
    ]
    lines = text.splitlines()
    start_idx: int | None = None
    for idx, line in enumerate(lines):
        if any(re.match(pat, line.strip(), flags=re.IGNORECASE) for pat in patterns):
            start_idx = idx + 1
            break
    if start_idx is None:
        return None

    body_lines: list[str] = []
    for line in lines[start_idx:]:
        if re.match(r"^##\s+", line):
            break
        body_lines.append(line)

    body = "\n".join(body_lines).strip()
    return body if body else None


def fallback_notes_from_git(tag: str, prev_tag: str | None, cwd: Path) -> str:
    rev_range = f"{prev_tag}..{tag}" if prev_tag else tag
    raw = run_git(["log", rev_range, "--pretty=format:%s"], cwd)
    if not raw:
        raw = run_git(["log", "-n", "20", "--pretty=format:%s"], cwd)

    buckets: dict[str, list[str]] = {
        "主要新功能": [],
        "改动部分": [],
        "修复部分": [],
        "优化部分": [],
    }
    for subject in [s.strip() for s in raw.splitlines() if s.strip()]:
        low = subject.lower()
        if any(k in low for k in ("fix", "bug", "crash", "修复", "回滚")):
            buckets["修复部分"].append(subject)
        elif any(k in low for k in ("perf", "opt", "memory", "trim", "优化", "内存")):
            buckets["优化部分"].append(subject)
        elif any(k in low for k in ("add", "feat", "new", "redesign", "新增", "重构")):
            buckets["主要新功能"].append(subject)
        else:
            buckets["改动部分"].append(subject)

    parts: list[str] = []
    for title in ("主要新功能", "改动部分", "修复部分", "优化部分"):
        items = buckets[title]
        if items:
            parts.append(f"### {title}\n\n" + "\n".join(f"- {item}" for item in items))
    return "\n\n".join(parts) if parts else "### 改动部分\n\n- 常规维护与稳定性改进。"


def detect_bundled_runtime(repo_root: Path) -> str:
    manifest = repo_root / "runtime-manifest.json"
    if manifest.is_file():
        try:
            data = json.loads(manifest.read_text(encoding="utf-8-sig"))
            ver = str(data.get("windhawkVersion", "")).strip()
            if ver:
                return f"Windhawk {ver}"
        except Exception:
            pass
    return "Windhawk 1.7.3"


def format_size(size_bytes: int) -> str:
    mb = size_bytes / (1024.0 * 1024.0)
    return f"{mb:.2f} MB（{size_bytes:,} 字节）"


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Generate GlideBar GitHub Release notes in Markdown."
    )
    parser.add_argument("--tag", required=True, help="Release tag, e.g. v1.0.0")
    parser.add_argument("--zip", required=True, help="Path to release zip archive")
    parser.add_argument("--changelog", default="CHANGELOG.md", help="Path to CHANGELOG.md")
    parser.add_argument("--repo", default="DevinKnox/GlideBar", help="GitHub owner/repo")
    parser.add_argument("--output", required=True, help="Output Markdown path")
    args = parser.parse_args()

    cwd = Path.cwd()
    zip_path = Path(args.zip)
    if not zip_path.is_file():
        print(f"错误：找不到发布产物文件 {zip_path}", file=sys.stderr)
        return 1

    zip_size = zip_path.stat().st_size
    zip_name = zip_path.name
    changelog_path = Path(args.changelog)
    prev_tag = find_previous_tag(args.tag, cwd)

    notes_body = extract_changelog_section(changelog_path, args.tag)
    if not notes_body:
        notes_body = fallback_notes_from_git(args.tag, prev_tag, cwd)

    runtime_label = detect_bundled_runtime(cwd)

    usage_section = (
        "### 下载与使用\n\n"
        f"1. 下载下方 `{zip_name}` 并解压到具有写入权限的本地目录（请保持 `work/portable` 等目录结构完整）。\n"
        "2. 双击运行 `GlideBar.exe`，打开「任务栏」页顶部的启用开关即可生效。\n"
        "3. 首次启用会在后台静默下载当前系统版本对应的任务栏调试符号（期间可随时点击开关安全取消），完成后下次启用仅需约 1～2 秒。\n"
        "4. 启用后关闭窗口将自动最小化到系统托盘低内存运行；如需完全退出，可点击底部「退出 GlideBar」或右键托盘图标选择退出。"
    )

    artifact_section = (
        "### 产物信息\n\n"
        "| 项目 | 说明 |\n"
        "| --- | --- |\n"
        f"| 文件名 | `{zip_name}` |\n"
        f"| 文件大小 | {format_size(zip_size)} |\n"
        "| 适用系统 | Windows 11 24H2 x64 |\n"
        f"| 内置运行时 | {runtime_label} |"
    )

    sections = [notes_body.strip(), usage_section, artifact_section]
    if prev_tag and args.repo:
        compare_url = f"https://github.com/{args.repo}/compare/{prev_tag}...{args.tag}"
        sections.append(f"**完整更新日志**：[{prev_tag}...{args.tag}]({compare_url})")

    final_markdown = "\n\n".join(sections) + "\n"
    out_path = Path(args.output)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(final_markdown, encoding="utf-8", newline="\n")
    print(f"已生成发布说明：{out_path}（{len(final_markdown)} 字符）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
