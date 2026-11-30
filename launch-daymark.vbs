Option Explicit

Dim shell, files, projectDir, executable
Set shell = CreateObject("WScript.Shell")
Set files = CreateObject("Scripting.FileSystemObject")
projectDir = files.GetParentFolderName(WScript.ScriptFullName)
executable = files.BuildPath(projectDir, "target\debug\daymark.exe")
shell.CurrentDirectory = projectDir
shell.Run """" & executable & """", 0, False
