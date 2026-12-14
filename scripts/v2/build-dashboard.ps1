# Run from the Rust workspace root before compiling ControlRoom.exe.
$ErrorActionPreference='Stop'
if(!(Test-Path -LiteralPath 'crates\windows\dashboard\Dashboard.cs' -PathType Leaf)){throw 'Use repository root'}
$version='1.0.4370.26'
$sha='1c0dacac84b70109b3fd42f90c53a0ba942abc3a87590d7a4e0ccd86e4a06cf4'
foreach($path in @('target','target\dashboard-sdk','target\dashboard')){
 if(!(Test-Path -LiteralPath $path)){$null=New-Item -ItemType Directory -Path $path}
 if((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Unexpected SDK location'}
}
$folder=Join-Path (Get-Location) 'target\dashboard-sdk'
$pkg=Join-Path $folder "Microsoft.Web.WebView2.$version.nupkg"
if(!(Test-Path -LiteralPath $pkg)){
 Invoke-WebRequest -Uri "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$version/microsoft.web.webview2.$version.nupkg" -OutFile $pkg -TimeoutSec 90
}
if((Get-FileHash -LiteralPath $pkg -Algorithm SHA256).Hash -ine $sha){throw 'Unexpected WebView2 package'}
dotnet nuget verify $pkg --all
if($LASTEXITCODE -ne 0){throw 'WebView2 NuGet verification failed'}
$z=[IO.Compression.ZipFile]::OpenRead($pkg)
try{
 foreach($entry in @('lib/net462/Microsoft.Web.WebView2.Core.dll','lib/net462/Microsoft.Web.WebView2.WinForms.dll',
   'runtimes/win-x64/native/WebView2Loader.dll','LICENSE.txt','NOTICE.txt')){
  $part=$z.GetEntry($entry)
  if(!$part){throw 'Missing SDK component'}
  $dest=Join-Path $folder $part.Name
  if((Test-Path -LiteralPath $dest) -and ((Get-Item -LiteralPath $dest).Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Unexpected SDK file'}
  [IO.Compression.ZipFileExtensions]::ExtractToFile($part,$dest,$true)
 }
} finally {$z.Dispose()}
$base=Join-Path (Get-Location) 'target\dashboard-sdk'
$build=Join-Path (Get-Location) 'target\dashboard'
if(!(Test-Path -LiteralPath $build)){ $null=New-Item -ItemType Directory -Path $build }
$managed=@('Microsoft.Web.WebView2.Core.dll','Microsoft.Web.WebView2.WinForms.dll')
foreach($f in ($managed+@('WebView2Loader.dll'))){
 $file=Join-Path $base $f
 $signed=Get-AuthenticodeSignature -LiteralPath $file
 if($signed.Status -ne 'Valid' -or $signed.SignerCertificate.Subject -notmatch 'Microsoft Corporation'){throw 'Microsoft signature missing'}
 [IO.File]::Copy($file,(Join-Path $build $f),$true)
}
$opts=@('/nologo','/target:winexe','/platform:x64','/optimize+','/utf8output','/codepage:65001',"/out:$build\OpenCodexDashboard.exe","/r:$build\Microsoft.Web.WebView2.Core.dll","/r:$build\Microsoft.Web.WebView2.WinForms.dll",'/r:System.Windows.Forms.dll','/r:System.Drawing.dll','/r:System.Core.dll','/r:System.dll','crates\windows\dashboard\Dashboard.cs')
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" @opts
if($LASTEXITCODE -ne 0){throw 'dashboard build'}
$hashSet=@('OpenCodexDashboard.exe','Microsoft.Web.WebView2.WinForms.dll','Microsoft.Web.WebView2.Core.dll','WebView2Loader.dll')|ForEach-Object {
  $h=(Get-FileHash -LiteralPath (Join-Path $build $_) -Algorithm SHA256).Hash.ToLowerInvariant()
  '    ("'+$_+'", "'+$h+'"),'
}
$defs="&[`n"+($hashSet -join "`n")+"`n]`n"
[IO.File]::WriteAllText((Join-Path (Get-Location) 'crates\windows\src\dashboard_pins.in'),$defs,[Text.UTF8Encoding]::new($false))
"compiled_pinned="+$hashSet.Count
