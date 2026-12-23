"""Opt-in per-user login helper and Finder Quick Action. Stores no keys."""
import argparse
import os
import pathlib
import plistlib
import shlex
import sys

p = argparse.ArgumentParser()
p.add_argument("binary", type=pathlib.Path)
p.add_argument("source", type=pathlib.Path)
p.add_argument("--restore", type=pathlib.Path)
p.add_argument("--device", default="mac" if sys.platform == "darwin" else "linux")
p.add_argument("--port", type=int, default=7440)
for flag in ("startup", "finder", "encrypt", "uninstall"):
    p.add_argument("--"+flag, action="store_true")
args = p.parse_args()
if not (args.startup or args.finder):
    p.error("Choose --startup or --finder")
if args.finder and sys.platform != "darwin":
    p.error("Finder is available on macOS")
exe = str(args.binary.resolve(strict=not args.uninstall))
root = str(args.source.resolve(strict=not args.uninstall))
home = pathlib.Path.home()

def write(path, data):
    if args.uninstall:
        path.unlink(missing_ok=True)
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    print("Installed", path)

if args.startup:
    if not args.restore and not args.uninstall:
        p.error("--startup requires --restore")
    cmd = [exe, "drive", "run", root, "--device", args.device, "--restore-dir",
           str(args.restore.resolve() if args.restore else ""), "--port", str(args.port), "--tray"]
    if args.encrypt:
        cmd.append("--encrypt")
    if sys.platform == "darwin":
        write(home / "Library/LaunchAgents/local.jalantol.drive.plist",
              plistlib.dumps(dict(Label="local.jalantol.drive", ProgramArguments=cmd, RunAtLoad=True)))
    else:
        def desktop_quote(arg):
            if any(c in arg for c in "\n\r"):
                p.error("Unsupported desktop entry argument")
            for c in ('\\', '"', '$', chr(96)):
                arg = arg.replace(c, '\\' + c)
            return '"' + arg.replace('\\','\\\\').replace('%','%%') + '"'
        entry = "[Desktop Entry]\nType=Application\nName=Jalantol Drive\nTerminal=false\nExec="
        write(home / ".config/autostart/jalantol-drive.desktop",
              (entry + " ".join(map(desktop_quote, cmd)) + "\n").encode())

if args.finder:
    service = home / "Library/Services/Preview in Jalantol.workflow/Contents"
    info = {"NSServices":[{"NSMenuItem":{"default":"Preview in Jalantol"},
            "NSMessage":"runWorkflowAsService","NSSendFileTypes":["public.folder"]}]}
    script = shlex.join([exe, "drive", "select", root]) + ' "$1" --port ' + str(args.port)
    action = dict(ActionBundlePath="/System/Library/Automator/Run Shell Script.action",
                  ActionName="Run Shell Script", BundleIdentifier="com.apple.RunShellScript",
                  ClassName="RunShellScriptAction", isViewVisible=True,
                  ActionParameters=dict(COMMAND_STRING=script, shell="/bin/sh", inputMethod=1))
    workflow = dict(AMApplicationBuild="523", AMApplicationVersion="2.10", fileType=1,
                    actions=[dict(action=action)], connectors={},
                    workflowMetaData=dict(workflowTypeIdentifier="com.apple.Automator.servicesMenu",
                    serviceInputTypeIdentifier="com.apple.Automator.fileSystemObject.folder",
                    serviceOutputTypeIdentifier="com.apple.Automator.nothing",
                    serviceProcessesInput=0))
    write(service / "Info.plist", plistlib.dumps(info))
    write(service / "document.wflow", plistlib.dumps(workflow))
    if args.uninstall and service.exists() and not any(service.iterdir()):
        service.rmdir()
        if not any(service.parent.iterdir()):
            service.parent.rmdir()
