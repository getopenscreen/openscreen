# Safe Interactive Key Injection for OpenScreen Native (Windows Credential Manager, UTF-8)
# Active provider: ElevenLabs (TTS + Voice Cloning + creatify-aurora-2 Video)
# Optional / currently disabled: Gemini (TTS + Chat + Veo 3.1), HeyGen (Avatar v3)
#
# Usage:
#   .\scripts\set-openscreen-tts-keys.ps1              # Interactive secure prompt (Enter to skip)
#   .\scripts\set-openscreen-tts-keys.ps1 -VerifyOnly  # Print redacted Vault & Env status only
#   .\scripts\set-openscreen-tts-keys.ps1 -Clear       # Delete OpenScreen keys from Credential Manager
[CmdletBinding()]
param(
    [switch]$VerifyOnly,
    [switch]$Clear
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class OpenScreenCredMan {
    private const uint CRED_TYPE_GENERIC = 1;
    private const uint CRED_PERSIST_LOCAL_MACHINE = 2;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct CREDENTIAL {
        public uint Flags;
        public uint Type;
        public string TargetName;
        public string Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public uint CredentialBlobSize;
        public IntPtr CredentialBlob;
        public uint Persist;
        public uint AttributeCount;
        public IntPtr Attributes;
        public string TargetAlias;
        public string UserName;
    }

    [DllImport("advapi32.dll", EntryPoint = "CredWriteW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CredWrite([In] ref CREDENTIAL userCredential, [In] uint flags);

    [DllImport("advapi32.dll", EntryPoint = "CredReadW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CredRead(string target, uint type, uint reservedFlag, out IntPtr credentialPtr);

    [DllImport("advapi32.dll", EntryPoint = "CredDeleteW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CredDelete(string target, uint type, uint flags);

    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern void CredFree([In] IntPtr cred);

    public static void WriteUtf8(string account, string secret) {
        byte[] bytes = Encoding.UTF8.GetBytes(secret);
        IntPtr blob = Marshal.AllocHGlobal(bytes.Length);
        try {
            Marshal.Copy(bytes, 0, blob, bytes.Length);
            var cred = new CREDENTIAL {
                Type = CRED_TYPE_GENERIC,
                TargetName = "OpenScreen/" + account,
                UserName = account,
                CredentialBlobSize = (uint)bytes.Length,
                CredentialBlob = blob,
                Persist = CRED_PERSIST_LOCAL_MACHINE
            };
            if (!CredWrite(ref cred, 0)) {
                throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            }
        } finally {
            for (int i = 0; i < bytes.Length; i++) Marshal.WriteByte(blob, i, 0);
            Array.Clear(bytes, 0, bytes.Length);
            Marshal.FreeHGlobal(blob);
        }
    }

    public static string ReadMaskedPreview(string account) {
        IntPtr ptr;
        if (!CredRead("OpenScreen/" + account, CRED_TYPE_GENERIC, 0, out ptr)) {
            return "Not set";
        }
        try {
            var cred = Marshal.PtrToStructure<CREDENTIAL>(ptr);
            if (cred.CredentialBlob == IntPtr.Zero || cred.CredentialBlobSize == 0) return "Empty";
            byte[] bytes = new byte[cred.CredentialBlobSize];
            Marshal.Copy(cred.CredentialBlob, bytes, 0, bytes.Length);
            string s = Encoding.UTF8.GetString(bytes);
            Array.Clear(bytes, 0, bytes.Length);
            if (s.Length <= 8) return string.Format("Vault (***, {0} B)", cred.CredentialBlobSize);
            return string.Format("Vault ({0}...{1}, {2} B)", s.Substring(0, 4), s.Substring(s.Length - 4), cred.CredentialBlobSize);
        } finally {
            CredFree(ptr);
        }
    }

    public static bool Delete(string account) {
        return CredDelete("OpenScreen/" + account, CRED_TYPE_GENERIC, 0);
    }
}
"@

function Read-SecretPlain([string]$Prompt) {
    $sec = Read-Host -Prompt $Prompt -AsSecureString
    if ($null -eq $sec -or $sec.Length -eq 0) { return $null }
    $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)
    try {
        $plain = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
        $trimmed = $plain.Trim()
        if ([string]::IsNullOrEmpty($trimmed)) { return $null }
        return $trimmed
    } finally {
        [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
    }
}

$Targets = @(
    @{ Label = "[Active]                        ElevenLabs API Key (TTS + Cloning + Video)"; Accounts = @("openscreen.tts.elevenlabs");                      EnvHint = "ELEVENLABS_API_KEY" },
    @{ Label = "[Optional / Currently disabled] Gemini API Key (TTS + Chat + Veo 3.1)";    Accounts = @("openscreen.tts.gemini", "openscreen.llm.google"); EnvHint = "GEMINI_API_KEY" },
    @{ Label = "[Optional / Currently disabled] HeyGen API Key (Avatar v3)";               Accounts = @("openscreen.tts.heygen");                          EnvHint = "HEYGEN_API_KEY" }
)

if ($Clear) {
    foreach ($t in $Targets) {
        foreach ($acct in $t.Accounts) {
            $ok = [OpenScreenCredMan]::Delete($acct)
            Write-Host ("  Cleared OpenScreen/{0} (existed={1})" -f $acct, $ok)
        }
    }
    exit 0
}

if (-not $VerifyOnly) {
    Write-Host "OpenScreen Native Vault Setup (Windows Credential Manager - UTF-8)" -ForegroundColor Cyan
    Write-Host "Input is masked, never echoed, and never stored in plaintext. Press Enter to skip.`n"
    foreach ($t in $Targets) {
        $val = Read-SecretPlain ("Enter {0} (Enter to skip)" -f $t.Label)
        if ($null -ne $val) {
            foreach ($acct in $t.Accounts) {
                [OpenScreenCredMan]::WriteUtf8($acct, $val)
            }
            Write-Host ("  [OK] Stored {0} in Windows Credential Manager." -f $t.Label) -ForegroundColor Green
        } else {
            Write-Host ("  [SKIP] Left {0} unchanged." -f $t.Label) -ForegroundColor DarkGray
        }
    }
    Write-Host ""
}

Write-Host "Current OpenScreen Vault & Env Status (Redacted):" -ForegroundColor Cyan
foreach ($t in $Targets) {
    $envVal = [Environment]::GetEnvironmentVariable($t.EnvHint)
    $envState = if ([string]::IsNullOrWhiteSpace($envVal)) { "unset" } else { "SET (overrides vault!)" }
    foreach ($acct in $t.Accounts) {
        $st = [OpenScreenCredMan]::ReadMaskedPreview($acct)
        Write-Host ("  OpenScreen/{0,-26} => {1,-26} | env:{2}={3}" -f $acct, $st, $t.EnvHint, $envState)
    }
}
