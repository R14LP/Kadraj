param(
    [string]$Version = "1.0.0.0",
    [string]$PackageName = "Kadraj.TapoC211",
    [string]$Publisher = "CN=Kadraj",
    [string]$PublisherDisplayName = "Kadraj",
    [switch]$SkipBuild,
    [switch]$SkipTestSign
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $Root

$ShortVer = ($Version -split '\.')[0..2] -join '.'
$OutRoot = Join-Path $Root "Yayin"
$StageRoot = Join-Path $Root "target\paket-stage"

# 1. Optional release build
if (-not $SkipBuild) {
    Write-Host "==> Release derlemesi calistiriliyor..." -ForegroundColor Cyan
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo build basarisiz oldu." }
    Get-Process -Name Kadraj -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 500
    Copy-Item -Force ".\target\release\kadraj.exe" ".\Kadraj.exe"
}

# 2. Locate Windows SDK tools (makeappx.exe, signtool.exe)
$KitsBin = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
$SdkDir = Get-ChildItem $KitsBin -Directory -ErrorAction SilentlyContinue |
    Sort-Object Name -Descending |
    ForEach-Object { Join-Path $_.FullName "x64" } |
    Where-Object { Test-Path (Join-Path $_ "makeappx.exe") } |
    Select-Object -First 1
if (-not $SdkDir) { throw "Windows 10/11 SDK (makeappx.exe) bulunamadi." }
$MakeAppx = Join-Path $SdkDir "makeappx.exe"
$SignTool = Join-Path $SdkDir "signtool.exe"
Write-Host "==> Windows SDK: $SdkDir" -ForegroundColor Gray

# 3. Locate bundled FFmpeg (resolved to real binary, not WinGet symlink)
$FfmpegExe = $null
$FfmpegLicense = $null
$LocalFf = Join-Path $Root "ffmpeg.exe"
if (Test-Path $LocalFf) {
    $FfmpegExe = $LocalFf
} else {
    $cmd = Get-Command ffmpeg.exe -ErrorAction SilentlyContinue
    if ($cmd) {
        $item = Get-Item $cmd.Source
        $FfmpegExe = if ($item.Target -and (Test-Path $item.Target)) { $item.Target } else { $cmd.Source }
    }
}
if ($FfmpegExe) {
    $ffDir = Split-Path -Parent (Split-Path -Parent $FfmpegExe)
    $lic = Join-Path $ffDir "LICENSE"
    if (Test-Path $lic) { $FfmpegLicense = $lic }
    Write-Host "==> FFmpeg bulundu: $FfmpegExe" -ForegroundColor Gray
} else {
    Write-Warning "ffmpeg.exe bulunamadi; tam paket ve MSIX FFmpeg olmadan olusturulacak."
}

# Clean staging & output dirs
if (Test-Path $StageRoot) { Remove-Item -Recurse -Force $StageRoot }
New-Item -ItemType Directory -Force -Path $OutRoot, (Join-Path $OutRoot "MicrosoftStore"), $StageRoot | Out-Null

# Whitelist of clean runtime files (NEVER includes hesap.dat, ayarlar.json, logs, or Medya)
$CoreFiles = @(
    "Kadraj.exe",
    "onnxruntime.dll",
    "person.onnx",
    "face.onnx",
    "KULLANIM.md",
    "face-license.txt",
    "person-license.txt",
    "ort-license.txt"
)
foreach ($f in $CoreFiles) {
    if (-not (Test-Path (Join-Path $Root $f))) { throw "Eksik dosya: $f" }
}

# 4. Portable Lightweight ZIP (without FFmpeg)
Write-Host "==> Tasinabilir (Hafif) ZIP olusturuluyor..." -ForegroundColor Cyan
$LiteDir = Join-Path $StageRoot "Kadraj-$ShortVer-Windows-x64-Hafif"
New-Item -ItemType Directory -Force -Path $LiteDir | Out-Null
foreach ($f in $CoreFiles) { Copy-Item (Join-Path $Root $f) $LiteDir }
$LiteZip = Join-Path $OutRoot "Kadraj-$ShortVer-Windows-x64-Hafif.zip"
if (Test-Path $LiteZip) { Remove-Item -Force $LiteZip }
Compress-Archive -Path "$LiteDir\*" -DestinationPath $LiteZip -CompressionLevel Optimal

# 5. Portable Full ZIP (with FFmpeg embedded for zero-setup end users)
if ($FfmpegExe) {
    Write-Host "==> Tasinabilir (Tam / Sifir Kurulum) ZIP olusturuluyor..." -ForegroundColor Cyan
    $FullDir = Join-Path $StageRoot "Kadraj-$ShortVer-Windows-x64-Tam"
    New-Item -ItemType Directory -Force -Path $FullDir | Out-Null
    foreach ($f in $CoreFiles) { Copy-Item (Join-Path $Root $f) $FullDir }
    Copy-Item $FfmpegExe (Join-Path $FullDir "ffmpeg.exe")
    if ($FfmpegLicense) { Copy-Item $FfmpegLicense (Join-Path $FullDir "ffmpeg-license.txt") }
    $FullZip = Join-Path $OutRoot "Kadraj-$ShortVer-Windows-x64-Tam.zip"
    if (Test-Path $FullZip) { Remove-Item -Force $FullZip }
    Compress-Archive -Path "$FullDir\*" -DestinationPath $FullZip -CompressionLevel Optimal
}

# 6. Generate Microsoft Store PNG assets from logo.rgba (256x256 raw RGBA at tail of logo.rgba)
Write-Host "==> Microsoft Store ikon varliklari (Assets) uretiliyor..." -ForegroundColor Cyan
$MsixStage = Join-Path $StageRoot "msix"
$AssetsDir = Join-Path $MsixStage "Assets"
New-Item -ItemType Directory -Force -Path $AssetsDir | Out-Null

Add-Type -AssemblyName System.Drawing
$rawLogo = [System.IO.File]::ReadAllBytes((Join-Path $Root "logo.rgba"))
$sizes = @(16, 24, 32, 48, 64, 128, 256)
$offset256 = 0
foreach ($s in $sizes) {
    if ($s -eq 256) { break }
    $offset256 += $s * $s * 4
}
$srcBmp = New-Object System.Drawing.Bitmap(256, 256, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$rect = New-Object System.Drawing.Rectangle(0, 0, 256, 256)
$bmpData = $srcBmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::WriteOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$bgra = New-Object byte[] (256 * 256 * 4)
for ($i = 0; $i -lt 256 * 256; $i++) {
    $si = $offset256 + $i * 4
    $di = $i * 4
    $bgra[$di + 0] = $rawLogo[$si + 2] # B
    $bgra[$di + 1] = $rawLogo[$si + 1] # G
    $bgra[$di + 2] = $rawLogo[$si + 0] # R
    $bgra[$di + 3] = $rawLogo[$si + 3] # A
}
[System.Runtime.InteropServices.Marshal]::Copy($bgra, 0, $bmpData.Scan0, $bgra.Length)
$srcBmp.UnlockBits($bmpData)

function Save-Tile {
    param([string]$Name, [int]$W, [int]$H, [double]$PadRatio, [bool]$FillDark)
    $dst = New-Object System.Drawing.Bitmap($W, $H, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($dst)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    if ($FillDark) {
        $g.Clear([System.Drawing.Color]::FromArgb(255, 7, 9, 8))
    } else {
        $g.Clear([System.Drawing.Color]::Transparent)
    }
    $iconSide = [int][Math]::Round([Math]::Min($W, $H) * (1.0 - $PadRatio * 2.0))
    $x = [int][Math]::Round(($W - $iconSide) / 2.0)
    $y = [int][Math]::Round(($H - $iconSide) / 2.0)
    $g.DrawImage($srcBmp, $x, $y, $iconSide, $iconSide)
    $g.Dispose()
    $dst.Save((Join-Path $AssetsDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
    $dst.Dispose()
}

Save-Tile "StoreLogo.png"                                  50  50  0.08 $false
Save-Tile "StoreLogo.scale-200.png"                       100 100  0.08 $false
Save-Tile "Square44x44Logo.png"                            44  44  0.06 $false
Save-Tile "Square44x44Logo.scale-200.png"                  88  88  0.06 $false
Save-Tile "Square44x44Logo.targetsize-24_altform-unplated.png"  24  24 0.04 $false
Save-Tile "Square44x44Logo.targetsize-48_altform-unplated.png"  48  48 0.04 $false
Save-Tile "Square44x44Logo.targetsize-256_altform-unplated.png" 256 256 0.04 $false
Save-Tile "Square150x150Logo.png"                         150 150  0.16 $false
Save-Tile "Square150x150Logo.scale-200.png"               300 300  0.16 $false
Save-Tile "Wide310x150Logo.png"                           310 150  0.14 $true
Save-Tile "Wide310x150Logo.scale-200.png"                 620 300  0.14 $true
Save-Tile "Square310x310Logo.png"                         310 310  0.18 $false
$srcBmp.Dispose()

# 7. Populate MSIX payload & write AppxManifest.xml
foreach ($f in $CoreFiles) { Copy-Item (Join-Path $Root $f) $MsixStage }
if ($FfmpegExe) {
    Copy-Item $FfmpegExe (Join-Path $MsixStage "ffmpeg.exe")
    if ($FfmpegLicense) { Copy-Item $FfmpegLicense (Join-Path $MsixStage "ffmpeg-license.txt") }
}

$Manifest = @"
<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  IgnorableNamespaces="uap rescap">

  <Identity
    Name="$PackageName"
    Publisher="$Publisher"
    Version="$Version"
    ProcessorArchitecture="x64" />

  <Properties>
    <DisplayName>Kadraj</DisplayName>
    <PublisherDisplayName>$PublisherDisplayName</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>

  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0" />
  </Dependencies>

  <Resources>
    <Resource Language="tr-TR" />
    <Resource Language="en-US" />
  </Resources>

  <Applications>
    <Application Id="Kadraj" Executable="Kadraj.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements
        DisplayName="Kadraj"
        Description="TP-Link Tapo C211 icin yerel RTSP/ONVIF kamera kontrolu, kisi/yuz takibi, kamera ustu katmanlar ve OBS sanal kamera"
        BackgroundColor="#070908"
        Square150x150Logo="Assets\Square150x150Logo.png"
        Square44x44Logo="Assets\Square44x44Logo.png">
        <uap:DefaultTile Wide310x150Logo="Assets\Wide310x150Logo.png" Square310x310Logo="Assets\Square310x310Logo.png">
          <uap:ShowNameOnTiles>
            <uap:ShowOn Tile="square150x150Logo" />
            <uap:ShowOn Tile="wide310x150Logo" />
            <uap:ShowOn Tile="square310x310Logo" />
          </uap:ShowNameOnTiles>
        </uap:DefaultTile>
      </uap:VisualElements>
    </Application>
  </Applications>

  <Capabilities>
    <Capability Name="internetClient" />
    <Capability Name="privateNetworkClientServer" />
    <rescap:Capability Name="runFullTrust" />
  </Capabilities>
</Package>
"@
[System.IO.File]::WriteAllText((Join-Path $MsixStage "AppxManifest.xml"), $Manifest, [System.Text.UTF8Encoding]::new($false))

# 8. Build Store-ready unsigned MSIX
$StoreMsix = Join-Path $OutRoot "MicrosoftStore\Kadraj-$ShortVer-x64.msix"
Write-Host "==> Microsoft Store MSIX paketleniyor..." -ForegroundColor Cyan
& $MakeAppx pack /o /d $MsixStage /p $StoreMsix
if ($LASTEXITCODE -ne 0) { throw "makeappx.exe basarisiz oldu." }

# 9. Optional local self-signed test MSIX for sideload testing on this PC
if (-not $SkipTestSign) {
    Write-Host "==> Yerel test icin imzali MSIX olusturuluyor..." -ForegroundColor Cyan
    $TestMsix = Join-Path $OutRoot "MicrosoftStore\Kadraj-$ShortVer-x64-TestImzali.msix"
    $CertCer = Join-Path $OutRoot "MicrosoftStore\Kadraj-Test-Sertifika.cer"
    Copy-Item -Force $StoreMsix $TestMsix

    $cert = Get-ChildItem Cert:\CurrentUser\My |
        Where-Object { $_.Subject -eq $Publisher -and $_.EnhancedKeyUsageList.ObjectId -contains "1.3.6.1.5.5.7.3.3" } |
        Sort-Object NotAfter -Descending |
        Select-Object -First 1
    if (-not $cert) {
        $cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher `
            -KeyUsage DigitalSignature -FriendlyName "Kadraj Local Test Signing" `
            -CertStoreLocation "Cert:\CurrentUser\My" `
            -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
    }
    Export-Certificate -Cert $cert -FilePath $CertCer -Force | Out-Null
    & $SignTool sign /fd SHA256 /sha1 $cert.Thumbprint $TestMsix
    if ($LASTEXITCODE -ne 0) { throw "signtool.exe basarisiz oldu." }
}

# 10. Generate SHA256 checksums for all release artifacts
$HashLines = Get-ChildItem $OutRoot -Recurse -File |
    Where-Object { $_.Extension -in ".zip", ".msix" } |
    ForEach-Object {
        $h = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
        $rel = $_.FullName.Substring($OutRoot.Length + 1)
        "$h  $rel"
    }
[System.IO.File]::WriteAllLines((Join-Path $OutRoot "SHA256SUMS.txt"), $HashLines)

# Clean staging
Remove-Item -Recurse -Force $StageRoot

Write-Host "`n==> Paketleme tamamlandi! Ciktilar:" -ForegroundColor Green
Get-ChildItem $OutRoot -Recurse -File | Select-Object @{N='Dosya';E={$_.FullName.Substring($OutRoot.Length+1)}}, @{N='MB';E={[math]::Round($_.Length/1MB,2)}} | Format-Table -AutoSize
