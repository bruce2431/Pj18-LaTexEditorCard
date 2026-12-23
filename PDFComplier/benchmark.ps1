# Run against a disposable copy of PHYSIC using the installed binary and the card protocol.
param(
    [ValidateRange(1,100)][int]$Runs=10,
    [ValidateRange(0,120)][int]$OpenSeconds=7,
    [ValidateRange(0,120)][int]$EditSeconds=0,
    [switch]$KeepCopy
)
$ErrorActionPreference='Stop'
$project=Split-Path $PSScriptRoot -Parent
$exe=Join-Path $project '.claude/preview/pdf/backend/PDFComplier.exe'
$source=Join-Path $project 'PHYSIC'
$text=[IO.File]::ReadAllText((Join-Path $source 'main.tex'))
$needle='经典物理在解释微观现象'
if(!$text.Contains($needle)){throw '未找到第四章的测试段落，请先更新本脚本的定位文字。'}
$root=Join-Path $project ('.pdf-benchmark-'+[Guid]::NewGuid().ToString('N'))
$book=Join-Path $root 'PHYSIC'
New-Item -ItemType Directory -Path $book | Out-Null
$server=$null
try {
    foreach($file in @('main.tex','main.pdf','main.synctex.gz','.build','image')){
        Copy-Item -LiteralPath (Join-Path $source $file) -Destination $book -Recurse -Force
    }
    $stdout=Join-Path $root 'out.log'
    $server=Start-Process -FilePath $exe -ArgumentList ('--no-open --port 0 --root "'+$root+'"') -WindowStyle Hidden -PassThru -RedirectStandardOutput $stdout -RedirectStandardError (Join-Path $root 'err.log')
    $url=$null
    for($i=0;$i -lt 100;$i++){
        Start-Sleep -Milliseconds 100
        if($server.HasExited){throw '无法启动本地服务'}
        if((Get-Content -LiteralPath $stdout -Raw) -match '(http://127\.0\.0\.1:\d+/)'){$url=$Matches[1];break}
    }
    if(!$url){throw '未读到服务端口'}
    $params=@{Method='POST';ContentType='application/json';TimeoutSec=30}
    $pre=Invoke-RestMethod ($url+'api/preload') @params -Body '{"book":"PHYSIC"}'
    Write-Host "是否调度预加载 $($pre.scheduled)，打开后等待 $OpenSeconds 秒"
    Start-Sleep -Seconds $OpenSeconds
    foreach($i in 1..$Runs){
        if($i -gt 1 -and $EditSeconds){Start-Sleep -Seconds $EditSeconds}
        $content=$text.Replace($needle,"第$i 次修改$needle")
        if($i -eq $Runs -and $Runs -gt 1){$content=$text}
        [IO.File]::WriteAllText((Join-Path $book 'main.tex'),$content,[Text.UTF8Encoding]::new($false))
        $watch=[Diagnostics.Stopwatch]::StartNew()
        $accepted=Invoke-RestMethod ($url+'api/compile') @params -Body '{"book":"PHYSIC","async":true}'
        if(!$accepted.accepted){throw '编译未受理'}
        do {
            Start-Sleep -Milliseconds 350
            $history=Invoke-RestMethod ($url+'api/history?limit=1&book=PHYSIC') -TimeoutSec 10
            $result=$history.records[0]
            if($watch.Elapsed.TotalSeconds -ge 600){throw '等待超时'}
        } while($history.compile.books.PHYSIC -or $result.ts -lt $accepted.ts)
        $watch.Stop()
        if(!$result.ok){throw $result.error}
        if($result.noop -or $result.chunks.rebuilt -ne 1 -or $result.timings[0].cid -ne 'ch4'){
            throw "未按预期单独重编 ch4，请检查当前书稿与缓存。$($result.log)"
        }
        $t=$result.timings[0]
        [PSCustomObject]@{
            Run=$i; Ready=$t.preload_ready; Used=$t.preloaded; Rebuilt=$result.chunks.rebuilt
            XeMs=[math]::Round($t.xelatex_ms); PdfMs=[math]::Round($t.xdvipdfmx_ms)
            BackendSec=$result.elapsed; ObservedSec=[math]::Round($watch.Elapsed.TotalSeconds,3)
            Pages=$result.pages
        }
    }
} finally {
    if($server -and !$server.HasExited){$server.Kill($true);$server.WaitForExit()}
    if($KeepCopy){Write-Host "临时副本 $root"}
    elseif((Resolve-Path -LiteralPath $root).Path -eq $root -and (Split-Path $root -Parent) -eq $project -and (Split-Path $root -Leaf) -match '^\.pdf-benchmark-[a-f0-9]{32}$'){
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}
