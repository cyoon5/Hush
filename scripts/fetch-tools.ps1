# Downloads the pinned tools that Hush bundles. Every download is checked against a
# SHA-256 hash before it is unpacked or used. To upgrade a tool, update its URL and hash.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$triple = 'x86_64-pc-windows-msvc'
$binaries = Join-Path $PSScriptRoot '..\src-tauri\binaries'
$work = Join-Path ([IO.Path]::GetTempPath()) ("hush-tools-" + [guid]::NewGuid().ToString('N'))

$tools = @(
    @{
        Name   = 'yt-dlp'
        Url    = 'https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp.exe'
        Sha256 = '622ed48023cac1daa52a3bf3a6ac38f03514de214b5f0fa069389fd0f6d17e5c'
        Files  = @{ 'yt-dlp.exe' = "yt-dlp-$triple.exe" }
    },
    @{
        Name   = 'deno'
        Url    = 'https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-pc-windows-msvc.zip'
        Sha256 = 'cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf'
        Files  = @{ 'deno.exe' = "deno-$triple.exe" }
    },
    @{
        Name   = 'ffmpeg'
        Url    = 'https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip'
        Sha256 = 'b6542fbb6d391bab3c52f77210e2403b3804b90241c3099f8497d8f4ca772536'
        Files  = @{
            'ffmpeg.exe'  = "ffmpeg-$triple.exe"
            'ffprobe.exe' = "ffprobe-$triple.exe"
            'LICENSE.txt' = 'ffmpeg-LICENSE.txt'
        }
    }
)

New-Item -ItemType Directory -Path $binaries, $work -Force | Out-Null
try {
    foreach ($tool in $tools) {
        $missing = @($tool.Files.Values | Where-Object { -not (Test-Path -LiteralPath (Join-Path $binaries $_)) })
        if ($missing.Count -eq 0) {
            Write-Output "$($tool.Name): already present"
            continue
        }

        $toolDir = Join-Path $work $tool.Name
        $unpacked = Join-Path $toolDir 'files'
        New-Item -ItemType Directory -Path $unpacked -Force | Out-Null
        $download = Join-Path $toolDir ([IO.Path]::GetFileName($tool.Url))

        Invoke-WebRequest -Uri $tool.Url -OutFile $download -UseBasicParsing
        $actual = (Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash
        if ($actual -ne $tool.Sha256) {
            throw "$($tool.Name): checksum mismatch. Expected $($tool.Sha256), got $actual."
        }

        if ($download.EndsWith('.zip')) {
            Expand-Archive -LiteralPath $download -DestinationPath $unpacked
        } else {
            Move-Item -LiteralPath $download -Destination $unpacked
        }

        foreach ($entry in $tool.Files.GetEnumerator()) {
            $found = @(Get-ChildItem -LiteralPath $unpacked -Recurse -File | Where-Object { $_.Name -eq $entry.Key })
            if ($found.Count -ne 1) {
                throw "$($tool.Name): expected one $($entry.Key), found $($found.Count)."
            }
            Copy-Item -LiteralPath $found[0].FullName -Destination (Join-Path $binaries $entry.Value) -Force
        }
        Write-Output "$($tool.Name): verified and installed"
    }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -Confirm:$false -ErrorAction SilentlyContinue
}
