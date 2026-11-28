/*
 * os/windows/lockdown.c — part of lugha_rt.c on Windows: process lockdown.
 * Once the runtime has made what `main` asked for, Windows limits the
 * whole process, C code and started programs included, for the two kinds
 * it can refuse from inside a process:
 *
 * - Without `Proc`, no new processes: the child-process mitigation policy,
 *   and a job allowing one active process, this one. Either alone refuses
 *   a child, so each covers a system that refuses the other. The job's
 *   only handle is closed once this process is in it: nothing left here
 *   can raise its limit, and an unnamed job can't be opened again.
 * - Without `Fs`, files are read-only: the process's own token drops to
 *   Low integrity, which Windows never lets it raise again. A Low process
 *   can read what a user can, and write only where Windows has labelled a
 *   place Low (`%LOCALAPPDATA%Low`). Handles already open (stdout sent to
 *   a file) keep what they were opened for. Programs it starts inherit
 *   the token, so they are Low too. A test holding `Dir` writes its own
 *   folder (`LUGHA_TEST_DIR`) still: that one folder is labelled Low
 *   first, as Linux's Landlock opens it to the test, if it is a real
 *   folder (not a link or junction) and empty, as `lughac test` makes it.
 *
 * The network can't be refused from inside a process on Windows (that
 * takes administrator rights, or an AppContainer chosen before a program
 * starts), so `Net` is bound by Lugha's own capability checks alone, and
 * the report says so. A part Windows refuses leaves the program
 * unlimited in that part, as on a Linux kernel without seccomp, and
 * `LUGHA_LOCKDOWN=report` says why.
 *
 * A fragment, not compiled on its own: joined last on Windows.
 */

/* The capability kinds, one bit each: what the compiler passes. */
enum {
    LOCK_FS = 1 << 0,
    LOCK_NET = 1 << 1,
    LOCK_PROC = 1 << 2,
    /* A test's folder (`LUGHA_TEST_DIR`): written beneath. */
    LOCK_TEST_DIR = 1 << 4,
};

/* The mitigation policy refusing this process any child: 0, or why not. */
static DWORD lock_child_policy(void) {
    PROCESS_MITIGATION_CHILD_PROCESS_POLICY policy;
    memset(&policy, 0, sizeof policy);
    policy.NoChildProcessCreation = 1;
    return SetProcessMitigationPolicy(ProcessChildProcessPolicy, &policy, sizeof policy)
               ? 0
               : GetLastError();
}

/* This process put in a job of its own allowing one active process, the
 * job's handle then closed: 0, or why not. A job closed with a process in
 * it lives on, its limits with it. */
static DWORD lock_child_job(void) {
    HANDLE job = CreateJobObjectW(NULL, NULL);
    if (job == NULL) {
        return GetLastError();
    }
    JOBOBJECT_BASIC_LIMIT_INFORMATION limits;
    memset(&limits, 0, sizeof limits);
    // No `JOB_OBJECT_LIMIT_BREAKAWAY_OK`: a child can't leave the job.
    limits.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.ActiveProcessLimit = 1;
    DWORD error = 0;
    if (!SetInformationJobObject(job, JobObjectBasicLimitInformation, &limits, sizeof limits) ||
        !AssignProcessToJobObject(job, GetCurrentProcess())) {
        error = GetLastError();
    }
    CloseHandle(job);
    return error;
}

/* This process's own primary token lowered to Low integrity: 0, or why
 * not. */
static DWORD lock_low_integrity(void) {
    HANDLE token;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT | TOKEN_QUERY, &token)) {
        return GetLastError();
    }
    DWORD error = 0;
    union {
        SID sid;
        BYTE bytes[SECURITY_MAX_SID_SIZE];
    } low;
    DWORD size = sizeof low;
    if (!CreateWellKnownSid(WinLowLabelSid, NULL, &low.sid, &size)) {
        error = GetLastError();
    } else {
        TOKEN_MANDATORY_LABEL label;
        memset(&label, 0, sizeof label);
        label.Label.Attributes = SE_GROUP_INTEGRITY;
        label.Label.Sid = &low.sid;
        if (!SetTokenInformation(token, TokenIntegrityLevel, &label,
                                 (DWORD)(sizeof label + GetLengthSid(&low.sid)))) {
            error = GetLastError();
        }
    }
    CloseHandle(token);
    return error;
}

/* Whether `path` is absolute: a drive and a separator, or a share. */
static bool lock_absolute(const wchar_t *path) {
    bool sep0 = path[0] == L'\\' || path[0] == L'/';
    bool sep1 = path[0] != 0 && (path[1] == L'\\' || path[1] == L'/');
    bool drive = ((path[0] >= L'A' && path[0] <= L'Z') || (path[0] >= L'a' && path[0] <= L'z')) &&
                 path[1] == L':' && (path[2] == L'\\' || path[2] == L'/');
    return drive || (sep0 && sep1);
}

/* Whether the folder open as `dir` holds nothing but `.` and `..`. */
static bool lock_empty(HANDLE dir) {
    // Room for a few entries at a time, aligned as the call needs.
    union {
        FILE_ID_BOTH_DIR_INFO info;
        BYTE bytes[4096];
    } buf;
    FILE_INFO_BY_HANDLE_CLASS class = FileIdBothDirectoryRestartInfo;
    while (GetFileInformationByHandleEx(dir, class, &buf, sizeof buf)) {
        class = FileIdBothDirectoryInfo;
        BYTE *at = buf.bytes;
        for (;;) {
            FILE_ID_BOTH_DIR_INFO *entry = (FILE_ID_BOTH_DIR_INFO *)at;
            DWORD units = entry->FileNameLength / sizeof(WCHAR);
            const WCHAR *name = entry->FileName;
            bool dots = (units == 1 && name[0] == L'.') ||
                        (units == 2 && name[0] == L'.' && name[1] == L'.');
            if (!dots) {
                return false;
            }
            if (entry->NextEntryOffset == 0) {
                break;
            }
            at += entry->NextEntryOffset;
        }
    }
    // Anything but the end of the listing is a failure: not known empty.
    return GetLastError() == ERROR_NO_MORE_FILES;
}

/* A test's own folder, `LUGHA_TEST_DIR`, labelled Low integrity so the
 * test can write beneath it once the token is Low: NULL when done, else
 * why not. Only a real folder, not a link or junction, and only an empty
 * one, checked and labelled through one handle, so nothing can swap the
 * folder in between. The label leaves with the folder. */
static const char *lock_test_folder(DWORD *error) {
    const wchar_t *path = _wgetenv(L"LUGHA_TEST_DIR");
    if (path == NULL || !lock_absolute(path)) {
        return "not an absolute path";
    }
    HANDLE dir = CreateFileW(path, READ_CONTROL | WRITE_OWNER | FILE_LIST_DIRECTORY,
                             FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                             OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                             NULL);
    if (dir == INVALID_HANDLE_VALUE) {
        *error = GetLastError();
        return "Windows refused";
    }
    const char *why = NULL;
    BY_HANDLE_FILE_INFORMATION info;
    if (!GetFileInformationByHandle(dir, &info)) {
        *error = GetLastError();
        why = "Windows refused";
    } else if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) {
        why = "a link";
    } else if (!(info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)) {
        why = "not a folder";
    } else if (!lock_empty(dir)) {
        why = "not empty";
    }
    if (why == NULL) {
        // One mandatory label: Low, no writing up from below it, inherited
        // by what is made beneath.
        union {
            SID sid;
            BYTE bytes[SECURITY_MAX_SID_SIZE];
        } low;
        DWORD size = sizeof low;
        union {
            ACL acl;
            BYTE bytes[256];
        } sacl;
        SECURITY_DESCRIPTOR sd;
        if (!CreateWellKnownSid(WinLowLabelSid, NULL, &low.sid, &size) ||
            !InitializeAcl(&sacl.acl, sizeof sacl, ACL_REVISION) ||
            !AddMandatoryAce(&sacl.acl, ACL_REVISION, OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                             SYSTEM_MANDATORY_LABEL_NO_WRITE_UP, &low.sid) ||
            !InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION) ||
            !SetSecurityDescriptorSacl(&sd, TRUE, &sacl.acl, FALSE) ||
            !SetKernelObjectSecurity(dir, LABEL_SECURITY_INFORMATION, &sd)) {
            *error = GetLastError();
            why = "Windows refused";
        }
    }
    CloseHandle(dir);
    return why;
}

/* `lugha_rt_lockdown(kinds)`: limits the process to the capability kinds
 * in `kinds` as far as Windows can; nothing printed unless
 * `LUGHA_LOCKDOWN=report`. */
void lugha_rt_lockdown(int64_t kinds) {
    // Each part's error, or 0 when it applied; unset when it wasn't needed.
    DWORD policy = 0;
    DWORD job = 0;
    DWORD integrity = 0;
    // The test's folder, while the token can still label it: why not, and
    // Windows' error.
    bool test_folder = !(kinds & LOCK_FS) && (kinds & LOCK_TEST_DIR) &&
                       _wgetenv(L"LUGHA_TEST_DIR") != NULL;
    const char *folder_not = NULL;
    DWORD folder_error = 0;
    if (test_folder) {
        folder_not = lock_test_folder(&folder_error);
    }
    if (!(kinds & LOCK_PROC)) {
        policy = lock_child_policy();
        job = lock_child_job();
    }
    if (!(kinds & LOCK_FS)) {
        integrity = lock_low_integrity();
    }
    // Helper threads started from now on are limited as this one is.
    helpers_allowed = true;
    const char *report = getenv("LUGHA_LOCKDOWN");
    if (report == NULL || strcmp(report, "report") != 0) {
        return;
    }
    fprintf(stderr, "lockdown: ");
    if ((kinds & (LOCK_PROC | LOCK_FS)) == (LOCK_PROC | LOCK_FS)) {
        fprintf(stderr, "nothing needed");
    }
    if (!(kinds & LOCK_PROC)) {
        if (policy == 0 || job == 0) {
            fprintf(stderr, "processes refused");
        } else {
            fprintf(stderr, "processes not refused (Windows refused both: error %lu, %lu)",
                    (unsigned long)policy, (unsigned long)job);
        }
    }
    if (!(kinds & LOCK_FS)) {
        fprintf(stderr, "%s", (kinds & LOCK_PROC) ? "" : ", ");
        if (integrity == 0) {
            fprintf(stderr, "files read-only");
        } else {
            fprintf(stderr, "files not limited (Windows refused: error %lu)",
                    (unsigned long)integrity);
        }
        if (test_folder && folder_not == NULL) {
            fprintf(stderr, ", test folder writable");
        } else if (test_folder && folder_error != 0) {
            fprintf(stderr, ", test folder not writable (%s: error %lu)", folder_not,
                    (unsigned long)folder_error);
        } else if (test_folder) {
            fprintf(stderr, ", test folder not writable (%s)", folder_not);
        }
    }
    fprintf(stderr, ", network not limited; net %s, proc %s, fs %s\n",
            (kinds & LOCK_NET) ? "held" : "refused", (kinds & LOCK_PROC) ? "held" : "refused",
            (kinds & LOCK_FS) ? "held" : "refused");
}
