// The shell our make for Windows starts, in place of Git's sh.exe: sh.exe --ovs "command".
// Git's programs read a command line from a Windows program by other rules than make writes it: they keep only the first
// 8 KB of an argument and turn \\ into \, without a word. ffmpeg has commands of up to 25 KB and an awk line with \\. So
// this reads the command by Windows' own rules and hands it to Git's sh as a file. The flag is our own because make starts
// simple commands itself, past any shell, when the flag is -c. OVS_SH: the path of Git's sh.exe.
#include <windows.h>
#include <shellapi.h>
#include <stdio.h>
#include <wchar.h>

static int fail(const wchar_t *what) {
  fwprintf(stderr, L"sh.exe (ovs): %ls failed, error %lu\n", what, GetLastError());
  return 127;
}

static int run(const wchar_t *sh, wchar_t *line) {
  STARTUPINFOW si = { sizeof si };
  PROCESS_INFORMATION pi;
  DWORD code = 127;
  if (!CreateProcessW(sh, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) return fail(L"starting sh");
  WaitForSingleObject(pi.hProcess, INFINITE);
  GetExitCodeProcess(pi.hProcess, &code);
  CloseHandle(pi.hThread);
  CloseHandle(pi.hProcess);
  return (int)code;
}

int main(void) {
  static wchar_t sh[MAX_PATH], dir[MAX_PATH], file[MAX_PATH], line[3 * MAX_PATH];
  static char text[200000];
  wchar_t *all = GetCommandLineW();
  int argc = 0, size, code;
  wchar_t **argv = CommandLineToArgvW(all, &argc);
  DWORD written = 0;
  HANDLE f;

  if (!GetEnvironmentVariableW(L"OVS_SH", sh, MAX_PATH)) return fail(L"reading OVS_SH");
  if (!argv) return fail(L"reading the command");
  if (argc != 3 || wcscmp(argv[1], L"--ovs")) {
    fwprintf(stderr, L"sh.exe (ovs): only sh --ovs \"command\" is known, got: %ls\n", all);
    return 127;
  }

  size = WideCharToMultiByte(CP_UTF8, 0, argv[2], -1, text, sizeof text - 1, NULL, NULL);
  if (!size) return fail(L"writing the command");
  text[size - 1] = '\n';
  if (!GetTempPathW(MAX_PATH, dir) || !GetTempFileNameW(dir, L"ovs", 0, file)) return fail(L"making a file");
  f = CreateFileW(file, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_TEMPORARY, NULL);
  if (f == INVALID_HANDLE_VALUE) return fail(L"making a file");
  if (!WriteFile(f, text, (DWORD)size, &written, NULL) || written != (DWORD)size) return fail(L"writing the command");
  CloseHandle(f);
  swprintf(line, 3 * MAX_PATH, L"sh \"%ls\"", file);
  code = run(sh, line);
  DeleteFileW(file);
  return code;
}
