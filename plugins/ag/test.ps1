# Checks the Lensed effect for Autograph with its test host, without Autograph.
# Usage: powershell -ExecutionPolicy Bypass -File plugins/ag/test.ps1 [-SkipBuild] [-Phase3] [-Binary <file>] [-Plate <plate.exr> -Rig <rig.json>]
# Builds (plugins/ag/build.ps1), writes a 960 by 540 depth of field scene (tests/dof_scene.py), and runs jobs of the test host on it:
#   - the effect's depth of field frame against lensed render of the same rig and plate;
#   - every Depth unit and value encoding, a radial depth, Depth as RGB and as Alpha, rows with negative row bytes, a Depth image of another size and place at render scale 1 and 0.5,
#     a stretched one against the same depth repeated to Source's size, and a render window smaller than the image, against the first frame;
#   - Autograph's behaviour: a blank image from an unconnected Depth, XY parameters already multiplied by the render scale, a layer centred origin, and its notifications (every change a user's edit,
#     the plugin's own writes reported late, every parameter reported when the panel shows): an override written back, Reset to lens, a row, a field one rig sets and another leaves out, and a rig file
#     set while a report of Lens is pending;
#   - a weak host that refuses parameter types, the Depth clip, and properties: no write through a null handle;
#   - readable messages, the near depth clamp and the depths it clamps, the quality kept when the depth of field is switched on, and the half resolution fallback of a frame that does not fit
#     (skipped on a GPU where a 1080p frame fits at -Share; 0.38 refuses a full resolution frame and fits a half one on a GPU with a 2 GB heap, and another GPU may need another).
#   - the composition camera (Autograph's metadata suite, emulated): its keyed focus and f-stop, the overlay's focus readout, keyed Focus (mm), the camera's focus against a 3D render's depth at another
#     Scene scale and Focus depth value, the camera's field of view for a depth measured from the camera, the warnings without a camera, the blur of a point through the lens fitted to a 35 mm and
#     an 85 mm camera against the camera's thin lens and against lensed render of the rig the effect rendered, Alpha through the lens of a white disc, and the new parameters edited in one turn.
# -Phase4 runs alone the check that a Build preset's surface list (written by the Lensed panel into Rig overrides) does not follow the lens to another rig file, set as Rig file or picked in Lens.
# -Phase3 runs those camera, focus, and alpha checks alone; -Binary <file> runs every job on another plugin binary in the bundle's folder (a broken build, to see a check fail).
# -Plate and -Rig add the comparison with lensed render for another plate (an EXR with RGBA and Z in mm) and rig.
# Needs uv for the Python of tests/dof_scene.py (numpy, OpenEXR); everything is written under plugins/ag/build/test.

param([switch]$SkipBuild, [string]$Plate = '', [string]$Rig = '', [double]$Share = 0.38, [switch]$Phase3, [switch]$Phase4, [string]$Binary = '')

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$build = Join-Path $PSScriptRoot 'build'
$out = Join-Path $build 'test'
$bundle = Join-Path $build 'ofx\lensed_autograph.ofx.bundle'
$testhost = Join-Path $build 'cmake\lensed_autograph_testhost.exe'
$lensed = Join-Path $repo 'engine\target\release\lensed.exe'
$script = Join-Path $PSScriptRoot 'tests\dof_scene.py'
New-Item -ItemType Directory -Force $out | Out-Null
$failures = 0

function Step($text) { Write-Host "== $text" }
function Fail($text) { Write-Host "FAIL $text"; $script:failures++ }
function Ok($text) { Write-Host "ok   $text" }
function Py([string[]]$arguments) {
    $text = & uv run --no-project --with numpy --with OpenEXR --with pillow python -I $script @arguments
    if ($LASTEXITCODE -ne 0) { throw "dof_scene.py $($arguments -join ' ') failed" }
    return ($text -join "`n")
}
function Slash($path) { return $path.Replace('\', '/') }

if (-not $SkipBuild) { & (Join-Path $PSScriptRoot 'build.ps1') }
if (-not (Test-Path $testhost)) { throw "$testhost is missing: run plugins/ag/build.ps1" }
if (-not (Get-Command uv -ErrorAction SilentlyContinue)) { throw 'uv is needed for tests/dof_scene.py' }

# A job of the test host: its directives, then its output, which must end in PASS unless -MayFail.
function Job($name, [string[]]$lines, [string[]]$options = @()) {
    $file = Join-Path $out "$name.txt"
    $log = Join-Path $out "$name.log"
    Set-Content -Encoding ascii $file $lines
    Remove-Item $log -ErrorAction SilentlyContinue
    $env:LENSED_OFX_LOG = $log
    if ($Binary) { $options += @('--binary', $Binary) }
    $text = & $testhost --job $bundle $file @options 2>&1 | Out-String
    Remove-Item Env:LENSED_OFX_LOG
    Write-Host $text.TrimEnd()
    if ($text -notmatch 'PASS job') { Fail "job $name" }
    return @{ text = $text; log = $(if (Test-Path $log) { Get-Content $log -Raw } else { '' }) }
}

# Rows switched off so the output is the depth of field alone, as lensed render's plate layer.
$plateOnly = @('choice sources Manual', 'param light 0', 'choice output plate') +
    @('primary', 'ghosts', 'barrel', 'starburst', 'glare', 'contamination', 'edgeScatter', 'bloom', 'halation', 'dust', 'noise', 'grain', 'response', 'lensBlur', 'hood', 'sensorResponse' | ForEach-Object { "param ${_}Enable 0" })

# Compares an effect frame with a reference (raw or an EXR's layer); fails past the relative sum and mean difference given.
function Compare-Frames($effect, $reference, $layer, $what, [double]$sumTol, [double]$meanTol, $crop = '') {
    $arguments = @('compare', $effect, $reference, $layer)
    if ($crop) { $arguments += @('--crop', $crop) }
    $j = (Py $arguments) | ConvertFrom-Json
    $line = "{0}: sum {1:G6} against {2:G6} (relative {3:E2}), mean |diff| {4:E2} of the mean, max |diff| {5:G3}" -f $what, $j.effectSum, $j.lensedSum, $j.sumRelDiff, $j.meanAbsDiffRel, $j.maxAbsDiff
    if ($j.sumRelDiff -le $sumTol -and $j.meanAbsDiffRel -le $meanTol) { Ok $line } else { Fail "$line (tolerance $sumTol, $meanTol)" }
    return $j
}

# A lens change drops a Build preset's surfaces and rim finish from the overrides, so the new lens renders its own prescription: the frame after the change equals the new lens alone.
function Invoke-Phase4 {
    Step 'A Build preset on one lens, then another lens: the new lens renders its own optics'
    $lenses = "$(Slash $bundle)/Contents/Resources/lenses"
    $over = Join-Path $out 'build_standard.json'
    Py @('build-override', (Join-Path $bundle 'Contents\Resources\lenses\dgauss.50mm.json'), 'standard', $over) | Out-Host
    $ov = (Get-Content $over -Raw).Trim()
    $dof = @('param rig_depthOfField_enabled 1', 'changed rig_depthOfField_enabled')
    $start = @("source $s/rgba.raw", "depth $s/z_mm.raw", 'choice depthUnit mm') + $plateOnly + @("param rigFile $lenses/dgauss.50mm.json", 'changed rigFile', "param rigOverrides $ov", 'changed rigOverrides',
        'expect-param-has rigOverrides "surfaces"')
    $routes = [ordered]@{
        'rigfile' = @("param rigFile $lenses/biogon-1951.21mm.json", 'changed rigFile')
        'lens'    = @('choice lens Spherical  |  Biogon 21mm f/4.5', 'changed lens', "expect-param rigFile $lenses/biogon-1951.21mm.json")
    }
    foreach ($k in $routes.Keys) {
        $r = Job "build_then_$k" ($start + $routes[$k] + @('print rigOverrides', 'expect-param-lacks rigOverrides "surfaces"', 'expect-param-lacks rigOverrides "edgeFinish"') + $dof + @("render switched 0 $s/../effect_build_$k.raw")) $ag
        if ($r.text -match 'PASS job') { Ok "Build preset then a lens change by $k`: no surface list or rim finish left in the overrides" }
    }
    # The new lens alone, with the one override the Build preset leaves that is not the lens's (it switched Edge scatter on, as on the Nuke node).
    # The same lens file written another way (backslashes, an upper case drive letter) is no lens change: the Build stays.
    $same = ("$lenses/dgauss.50mm.json" -replace '/', '\')
    $same = $same.Substring(0, 1).ToUpper() + $same.Substring(1)
    $r = Job 'build_same_file' ($start + @("param rigFile $same", 'changed rigFile', 'expect-param-has rigOverrides "surfaces"', 'expect-param-has rigOverrides "edgeFinish"')) $ag
    if ($r.text -match 'PASS job') { Ok 'the same lens file written with backslashes keeps the Build preset' }
    Job 'biogon_alone' (@("source $s/rgba.raw", "depth $s/z_mm.raw", 'choice depthUnit mm') + $plateOnly + @("param rigFile $lenses/biogon-1951.21mm.json", 'changed rigFile', 'param rigOverrides {"edgeScatter":{"enabled":true}}', 'changed rigOverrides') + $dof +
        @("render alone 0 $s/../effect_biogon.raw")) $ag | Out-Null
    # Frames of the same rig differ by up to about 1.5e-5 from one job to the next on this GPU; a Build preset changes its own lens's frame by 5e-3, and the old
    # lens's surfaces left behind changed the new lens's by 4e-1, so 1e-4 tells them apart.
    foreach ($k in $routes.Keys) {
        Compare-Frames (Join-Path $out "effect_build_$k.raw") (Join-Path $out 'effect_biogon.raw') '' "lens changed by $k after a Build preset, against the new lens alone" 1e-4 1e-4 | Out-Null
    }
    # The Build preset still applies on the lens it was made for: with the same override the frame differs from the lens alone.
    Job 'dgauss_build' (@("source $s/rgba.raw", "depth $s/z_mm.raw", 'choice depthUnit mm') + $plateOnly + @("param rigFile $lenses/dgauss.50mm.json", 'changed rigFile', "param rigOverrides $ov", 'changed rigOverrides') + $dof +
        @("render built 0 $s/../effect_dgauss_build.raw", 'param rigOverrides', 'changed rigOverrides') + $dof + @("render plain 0 $s/../effect_dgauss.raw")) $ag | Out-Null
    $j = (Py @('compare', (Join-Path $out 'effect_dgauss_build.raw'), (Join-Path $out 'effect_dgauss.raw'), '')) | ConvertFrom-Json
    if ($j.meanAbsDiffRel -gt 1e-4) { Ok ("the Build override changes the frame of its own lens (mean |diff| {0:E2})" -f $j.meanAbsDiffRel) } else { Fail 'the Build override does not change the frame of its own lens, so the lens change check proves nothing' }
}

Step 'Scene'
$scene = Join-Path $out 'scene'
Py @('scene', (Join-Path $repo 'lenses\dgauss.50mm.json'), $scene, '960', '540') | Out-Host
$sceneRig = Slash (Join-Path $scene 'rig.json')
$s = Slash $scene
$ag = @('--host', 'net.maxon.Autograph 2027', '--autograph')
if ($Phase4) {
    Invoke-Phase4
    if ($failures) { Write-Host "plugins/ag/test.ps1 -Phase4: $failures failures"; exit 1 }
    Write-Host 'plugins/ag/test.ps1 -Phase4: all checks passed'
    exit 0
}

# lensed render on an integrated GPU refuses a 1080p depth of field at its default budget (a quarter of the adapter's memory); a fraction lifts that, as the effect's memory share does.
# It is set for lensed render alone, since the engine in the effect would take it over its memory share too.
function Lensed([string[]]$arguments) {
    $held = $env:LENSED_GPU_BUDGET
    if (-not $held) { $env:LENSED_GPU_BUDGET = '0.9' }
    try { & $lensed @arguments | Out-Host } finally { $env:LENSED_GPU_BUDGET = $held }
    if ($LASTEXITCODE -ne 0) { throw 'lensed render failed' }
}

# The lines every frame of the scene starts with, and the options of a host that behaves as Autograph.
$base = @("source $s/rgba.raw", "param rigFile $sceneRig", 'param rigOverrides') + $plateOnly
$ag = @('--host', 'net.maxon.Autograph 2027', '--autograph')

# -Phase3 runs only the checks of the composition camera, the focus, and the alpha.
if (-not $Phase3) {
    Step 'lensed render of the scene'
    $ref = Join-Path $out 'ref'
    Lensed @('render', '--rig', $sceneRig, '--depth-layer', (Join-Path $scene 'plate.exr'), '--depth-channel', 'Z', '--depth-unit', 'mm', '--emitter', '0,0,0,0', '--layers', 'plate', '--out', $ref)
    $refExr = Get-ChildItem $ref -Filter '*_ghosts.exr' | Select-Object -First 1

    Step 'The effect against lensed render, and every way of reading the depth'
    $base = @("source $s/rgba.raw", "param rigFile $sceneRig", 'param rigOverrides') + $plateOnly
    $frames = [ordered]@{
        'mm'       = @("depth $s/z_mm.raw", 'choice depthUnit mm')
        'm'        = @("depth $s/z_m.raw", 'choice depthUnit m')
        'inverse'  = @("depth $s/z_inv_m.raw", 'choice depthUnit m', 'choice depthEncoding Inverse (1 / distance)')
        'norm'     = @("depth $s/z_norm.raw", 'choice depthUnit m', 'choice depthEncoding Normalized, 0 near', 'param depthNear 0.5', 'param depthFar 50')
        'norm1'    = @("depth $s/z_norm1.raw", 'choice depthEncoding Normalized, 1 near')
        '3d'       = @("depth $s/z_3d.raw", 'choice depthUnit Autograph 3D units', 'param depthSceneScale 1', 'choice depthEncoding Distance')
        'radial'   = @("depth $s/z_radial_3d.raw", 'choice depthUnit Autograph 3D units', 'choice depthKind From the camera', 'param depthFov 39.5977')
        'padded'   = @("source $s/rgba.raw -480 -270", "depth $s/z_pad_mm.raw -544 -334", 'choice depthUnit mm', 'choice depthKind Along the view axis')
        'rgb'      = @("source $s/rgba.raw", "depth $s/z_mm.raw rgb")
        'alpha'    = @("depth $s/z_mm.raw alpha")
        'halfup'   = @("depth $s/z_half_up_mm.raw")
        'stretch'  = @("depth $s/z_half_mm.raw", 'choice depthFit Stretch to Source')
    }
    $lines = $base
    foreach ($k in $frames.Keys) { $lines += $frames[$k] + @("render $k 0 $s/../effect_$k.raw") }
    $lines += @('choice depthFit By position', 'render cropped 0 -', 'expect-message covers 25%')
    # A render window smaller than the image: only it is written, as the whole frame's pixels there.
    $lines += @("depth $s/z_mm.raw", 'window 100 50 700 400', "render window 0 $s/../effect_window.raw", 'window off')
    $r = Job 'readings' $lines
    Compare-Frames (Join-Path $out 'effect_mm.raw') $refExr.FullName 'plate' 'effect against lensed render' 1e-5 1e-5 | Out-Null
    # The readings are the same depths in other forms; a one pixel shift of the depth gives about 5e-4 here, so 1e-5 catches it.
    foreach ($k in @('m', 'inverse', 'norm', 'norm1', '3d', 'radial', 'padded', 'rgb', 'alpha')) {
        Compare-Frames (Join-Path $out "effect_$k.raw") (Join-Path $out 'effect_mm.raw') '' "depth read as $k against mm" 1e-5 1e-5 | Out-Null
    }
    # A depth of half the size stretched over Source reads each pixel's nearest depth pixel: the same depth repeated two by two to Source's size, read by position.
    Compare-Frames (Join-Path $out 'effect_stretch.raw') (Join-Path $out 'effect_halfup.raw') '' 'half size depth stretched against it repeated to full size' 1e-5 1e-5 | Out-Null
    # Rows 140 to 490 from the top are canonical y 400 down to 50.
    Compare-Frames (Join-Path $out 'effect_window.raw') (Join-Path $out 'effect_mm.raw') '' 'render window against the whole frame there' 1e-5 1e-5 '100,140,700,490' | Out-Null

    Step 'Negative row bytes, and Source and Depth of other bounds at render scale 0.5'
    $flip = @("source $s/rgba.raw", "depth $s/z_mm.raw", 'choice depthUnit mm', 'flip source', 'flip depth', 'flip output', "render flipped 0 $s/../effect_flipped.raw")
    Job 'flipped' ($base + $flip) | Out-Null
    Compare-Frames (Join-Path $out 'effect_flipped.raw') (Join-Path $out 'effect_mm.raw') '' 'rows top first with negative row bytes against the first frame' 1e-5 1e-5 | Out-Null
    $halfBounds = @('choice depthUnit mm', 'scale 0.5', "source $s/rgba_half.raw -240 -135", "depth $s/z_half_mm.raw -240 -135", "render half_same 0 $s/../effect_half_same.raw",
        "depth $s/z_half_pad_mm.raw -272 -167", "render half_padded 0 $s/../effect_half_padded.raw")
    Job 'half_bounds' ($base + $halfBounds) @('--host', 'net.maxon.Autograph 2027', '--autograph') | Out-Null
    Compare-Frames (Join-Path $out 'effect_half_padded.raw') (Join-Path $out 'effect_half_same.raw') '' 'scale 0.5, a larger Depth at another origin against one of Source''s bounds' 1e-5 1e-5 | Out-Null

    Step 'Autograph: blank unconnected Depth, XY parameters at the render scale, centred origin'
    # The card at the focus is centred at 0.42 across and 0.5 down: canonical (-76.8, 0) of the layer centred 960 by 540 frame.
    $point = @('choice focusFrom Point', 'param focusPoint -76.8 0', 'param rig_depthOfField_enabled 1')
    $half = @("source $s/rgba_half.raw -240 -135", "depth $s/z_half_mm.raw -240 -135", 'choice depthUnit mm', 'scale 0.5', 'render point_half 0 -')
    $r1 = Job 'autograph' ($base + $point + $half + @('undepth', 'render unconnected 0 -', 'expect-message Depth input is not connected')) @('--host', 'net.maxon.Autograph 2027', '--blank', '--autograph')
    $r2 = Job 'stock_scaling' ($base + $point + $half) @()
    foreach ($pair in @(@('Autograph, points already scaled', $r1), @('a host that leaves the points in canonical coordinates', $r2))) {
        if ($pair[1].log -match 'focus frame 0: from Point, depth ([0-9.e+]+) mm') {
            $d = [double]$matches[1]
            if ([math]::Abs($d - 3000) -lt 1) { Ok "$($pair[0]): Focus point reads the card's depth, $d mm" } else { Fail "$($pair[0]): Focus point reads $d mm, not the card's 3000" }
        } else { Fail "$($pair[0]): no focus line in the log" }
    }

    Step 'A weak host'
    $r = Job 'weak' ($base + @("depth $s/z_mm.raw", 'render weak 0 -', 'expect-message Depth input is not connected')) @('--weak')
    if ($r.text -match 'described: (\d+) parameters, (\d+) clips, (\d+) parameters refused, (\d+) null') {
        if ([int]$matches[4] -eq 0 -and [int]$matches[3] -gt 0) { Ok "weak host: $($matches[1]) parameters and $($matches[2]) clips defined, $($matches[3]) parameters refused, no null handle write" } else { Fail "weak host: $($matches[3]) parameters refused, $($matches[4]) null handle writes" }
    } else { Fail 'weak host: no summary line from the test host' }

    Step "Autograph's notifications: every change a user's edit, the plugin's own writes reported late, every parameter reported when the panel shows"
    $rigs = Join-Path $out 'rigs'
    Py @('rigs', (Join-Path $repo 'lenses\dgauss.50mm.json'), $rigs) | Out-Host
    $rigA = Slash (Join-Path $rigs 'rigA.json')
    $rigB = Slash (Join-Path $rigs 'rigB.json')
    $ag = @('--host', 'net.maxon.Autograph 2027', '--autograph')
    $scenarios = [ordered]@{
        # The panel shown right after create writes nothing, and keeps a manual source the user switched off.
        'burst'  = @('burst', 'expect-param rigOverrides', 'param light 0', 'changed light', 'burst', 'burst', 'expect-param light 0')
        # An override the plugin wrote, cleared, and written back by a script as the same text stays, and the panel's report does not turn the field's old value into one.
        'echo'   = @("param rigFile $rigB", 'changed rigFile', 'param rig_iris_fNumber 4', 'changed rig_iris_fNumber', 'expect-param rigOverrides {"iris":{"fNumber":4}}',
                     'param rigOverrides', 'changed rigOverrides', 'expect-param rig_iris_fNumber 2', 'param rigOverrides {"iris":{"fNumber":4}}', 'changed rigOverrides',
                     'expect-param rig_iris_fNumber 4', 'burst', 'burst', 'expect-param rigOverrides {"iris":{"fNumber":4}}')
        # Reset to lens after the Edge scatter row was switched on leaves no override, no finish, and the row off, through the panel's reports.
        'reset'  = @("param rigFile $rigB", 'changed rigFile', 'param edgeScatterEnable 1', 'changed edgeScatterEnable', 'expect-param rig_lens_edgeFinish 2', 'changed resetToLens',
                     'expect-param rigOverrides', 'expect-param rig_lens_edgeFinish 0', 'expect-param edgeScatterEnable 0', 'burst', 'burst', 'expect-param rigOverrides', 'expect-param edgeScatterEnable 0')
        # A field the first rig sets (lens.edgeFinish "inked") and the second leaves out shows its default on the second, and the panel's report makes no override of it.
        'null'   = @("param rigFile $rigA", 'changed rigFile', 'expect-param rig_lens_edgeFinish 2', "param rigFile $rigB", 'changed rigFile', 'expect-param rig_lens_edgeFinish 0',
                     'burst', 'burst', 'expect-param rigOverrides')
        # A rig file a script sets while a report of Lens is pending stays.
        'lens'   = @("param rigFile $rigB", 'changed lens', 'changed rigFile', 'burst', 'burst', "expect-param rigFile $rigB")
        # The same when Autograph has also put Lens back to its default (the library's Double Gauss) over the plugin's own write before it reports it.
        # The create-time reports are dropped first, so the report of Lens comes before anything resyncs it and reaches the rule.
        'lens_reset' = @('drop-echoes', "param rigFile $rigB", 'choice lens Spherical  |  Double Gauss 50mm', 'changed lens', 'changed rigFile', 'burst', "expect-param rigFile $rigB")
        # A real pick of a lens after the host put the rig file back without a report is taken.
        'rigmoved' = @('drop-echoes', "param rigFile $(Slash $bundle)/Contents/Resources/lenses/dgauss.50mm.json", 'param lens 5', 'changed lens', 'expect-param lens 5', 'burst', 'expect-param lens 5')
        # Three edits made in one turn and reported one by one each take effect, as when reported one at a time.
        'sameturn' = @("param rigFile $rigB", 'param rigOverrides', 'changed rigFile', 'choice sources Plate', 'changed sources', 'param light 0', 'changed light',
                       'param rig_iris_fNumber 4', 'choice sources Manual', 'param barrelEnable 1', 'changed rig_iris_fNumber', 'changed sources', 'changed barrelEnable',
                       'expect-param light 1', 'expect-param barrelEnable 1', 'expect-param-has rigOverrides "fNumber":4', 'expect-param-has rigOverrides "barrel":{', 'burst', 'expect-param barrelEnable 1', 'expect-param light 1')
        # The default positions, with no frame size at create, are placed when the frame comes, by the panel's reports alone.
        'place'  = @("source $s/rgba.raw -480 -270", 'burst', 'expect-param fractionsPlaced 1', 'expect-param lightPosition 172.8', 'expect-param focusPoint 0')
    }
    foreach ($k in $scenarios.Keys) {
        $r = Job "notes_$k" $scenarios[$k] $ag
        if ($r.text -match 'PASS job') { Ok "Autograph notifications: $k" }
    }

    Step 'Messages, the near depth clamp, and the quality kept when the depth of field is switched on'
    $lines = @("source $s/rgba.raw", "depth $s/z_m.raw", 'param rigFile C:/no such folder/missing.json', 'param lensRef pack:100%-missing/lens.json', 'fail missing_rig 0', 'expect-message 100%-missing') +
        @("param rigFile $sceneRig") + $plateOnly + @('choice depthUnit cm', 'render clamp 0 -', 'expect-message nearer than') +
        @("param rigFile $(Slash $bundle)/Contents/Resources/lenses/dgauss.50mm.json", 'param rigOverrides', 'choice rig_depthOfField_quality preview', 'changed rig_depthOfField_quality', 'param rig_depthOfField_enabled 1', 'changed rig_depthOfField_enabled', 'print rigOverrides')
    $r = Job 'messages' $lines
    # Metres read as centimetres put part of the scene nearer than the clamp: exactly the depths below it are drawn at it, and none nearer stays.
    if ($r.log -match 'depth frame 0: (\d+) of (\d+) depths nearer than ([0-9.e+-]+) mm drawn at it, nearest now ([0-9.e+-]+) mm') {
        $n = [long]$matches[1]; $total = [long]$matches[2]; $minMm = [double]$matches[3]; $nearest = [double]$matches[4]
        $count = (Py @('count-below', (Join-Path $scene 'z_m.raw'), '10', $matches[3])).Trim() -split ' '
        if ($n -eq [long]$count[0] -and $n -gt 0 -and $n -lt $total -and [math]::Abs($nearest - $minMm) -le 1e-3 * $minMm) { Ok "near clamp: $n of $total depths below $minMm mm drawn at it, as the input has $($count[0]) there; nearest now $nearest mm" }
        else { Fail "near clamp: $n of $total depths clamped at $minMm mm, the input has $($count[0]) below it; nearest now $nearest mm" }
    } else { Fail 'near clamp: no clamp line in the log' }
    if ($r.text -match 'rigOverrides = (.*)') {
        $o = $matches[1] | ConvertFrom-Json
        $dof = $o.depthOfField
        if ($dof.enabled -and $dof.quality -eq 'preview' -and $dof.fill) { Ok "switching the depth of field on keeps quality $($dof.quality) and turns fill on: $($matches[1])" } else { Fail "overrides after switching the depth of field on: $($matches[1])" }
    }

    Step "Half resolution fallback at 1920 by 1080, memory share $Share"
    $big1080 = Join-Path $out 'scene1080'
    Py @('scene', (Join-Path $repo 'lenses\dgauss.50mm.json'), $big1080, '1920', '1080') | Out-Host
    $b1 = Slash $big1080
    # The engine's memory plan near the limit is not the same from run to run, so a few shares around -Share are tried until one refuses the full frame and fits the half one.
    $done = $false
    foreach ($tryShare in @(0, -0.01, 0.01, -0.02, 0.02 | ForEach-Object { [math]::Round($Share + $_, 3) })) {
        $mem = @("source $b1/rgba.raw", "depth $b1/z_mm.raw", "param rigFile $b1/rig.json", 'param rigOverrides', 'choice depthUnit mm') + $plateOnly +
            @("param memoryShare $tryShare", 'render first 0 -', 'render next 1 -', 'param rig_iris_blades 7', 'changed rig_iris_blades', 'render after_edit 2 -')
        # As Autograph, whose instances share one GPU engine that takes the whole share; on another host the stock pool of two halves it.
        $file = Join-Path $out 'fallback.txt'
        $log = Join-Path $out 'fallback.log'
        Set-Content -Encoding ascii $file $mem
        Remove-Item $log -ErrorAction SilentlyContinue
        $env:LENSED_OFX_LOG = $log
        $text = & $testhost --job $bundle $file --host 'net.maxon.Autograph 2027' --autograph 2>&1 | Out-String
        Remove-Item Env:LENSED_OFX_LOG
        $flog = if (Test-Path $log) { Get-Content $log -Raw } else { '' }
        $refused = ([regex]::Matches($flog, 'full resolution depth of field refused')).Count
        # A share that refuses the full frame decides: every frame must then be drawn, the first at half with the warning, and the later ones start at half with no second refusal.
        if ($refused -ge 1) {
            $passed = $text -match 'PASS job'
            $first = $text -match 'RENDER first[^\n]*drawn at half'
            $halves = ([regex]::Matches($flog, '(?m)^frame [12]: depth of field on with depth, blur half')).Count
            if ($passed -and $refused -eq 1 -and $first -and $halves -eq 2) { Ok "fallback at share ${tryShare}: refused once at full, drawn at half with the warning; the next frame and a frame after an unrelated edit start at half" }
            else { Fail "fallback at share ${tryShare}: job passed $passed, $refused refusals at full, warning on the first frame $first, $halves later frames at half" }
            $done = $true
            break
        }
        if ($text -notmatch 'PASS job') {
            Fail "fallback at share ${tryShare}: a frame failed without a refusal at full"
            $done = $true
            break
        }
        Write-Host "share ${tryShare}: $refused refusals at full, $(if ($text -match 'PASS job') { 'every frame drawn' } else { 'a frame failed' })"
    }
    if (-not $done) { Write-Host "skip half resolution fallback: no share near $Share refused a full frame and drew a half one on this GPU" }
}

Step 'The composition camera: keyed focus and f-stop, the overlay readout, and keyed Focus (mm)'
# Autograph's camera through its metadata suite: the focus distance in composition pixels (960 a 3D unit), here 5 units at frame 0 and 2 at frame 24, and the f-stop 2.8 to 8.
$camera = @('choice camera Follow composition camera', 'camera focal 35', 'camera fov 54.4322 32.2700', 'camera filmback 36 20.25', 'camera fit OfxCameraFilmFitHorizontal',
    'camera-key focus 0 4800', 'camera-key focus 24 1920', 'camera-key fstop 0 2.8', 'camera-key fstop 24 8')
$keyed = @("depth $s/z_3d.raw", 'choice depthUnit Autograph 3D units', 'param depthSceneScale 1', 'choice focusFrom Camera') + $camera +
    @("render k0 0 $s/../effect_k0.raw", 'overlay 0', 'expect-overlay 5000 mm = 5 units', 'render k12 12 -', 'overlay 12', 'expect-overlay 3500 mm = 3.5 units', 'render k24 24 -', 'overlay 24', 'expect-overlay for the camera''s f/8',
      "render k0again 0 $s/../effect_k0again.raw",
      'choice camera Off', 'choice focusFrom Distance', 'key focusDistance 0 5000', 'key focusDistance 24 2000', 'render d12 12 -', 'overlay 12', 'expect-overlay lens focus 3500 mm = 3.5 units (Distance)',
      'key focusDistance 24 3000', 'overlay 12', 'expect-overlay the focus shows once this frame renders')
$r = Job 'camera_keyed' ($base + $keyed) $ag
# The f-number the camera's f-stop gives is checked on the picture (the blur of a point, below); here the focus.
$want = @{ 0 = 5000; 12 = 3500; 24 = 2000 }
foreach ($f in @(0, 12, 24)) {
    $d = if ($r.log -match "(?m)^focus frame ${f}: from Camera, depth ([0-9.e+]+) mm") { [double]$matches[1] } else { -1 }
    if ([math]::Abs($d - $want[$f]) -le 1e-6 * $want[$f]) { Ok "frame ${f}: the camera's keyed focus is a depth of $d mm" } else { Fail "frame ${f}: the camera's focus gave $d mm, not $($want[$f])" }
}
# The camera's width and focus are solved on this frame's own patch, so frame 0 rendered after frame 24 is frame 0 rendered first.
Compare-Frames (Join-Path $out 'effect_k0again.raw') (Join-Path $out 'effect_k0.raw') '' 'frame 0 again after frames 12 and 24 against frame 0 first' 1e-6 1e-5 | Out-Null
if ($r.log -match '(?m)^focus frame 12: from Distance, depth \S+ mm, focus ([0-9.e+]+) mm' -and [math]::Abs([double]$matches[1] - 3500) -le 1e-6) { Ok 'keyed Focus (mm) at frame 12 of keys 5000 at 0 and 2000 at 24: 3500 mm' } else { Fail 'keyed Focus (mm) did not give 3500 mm at frame 12' }

Step "The camera's focus and a 3D render's depth agree, and Focus depth value reads as the Depth input"
# Scene scale 2: the card 3 units away is 6000 mm, and the camera focused 3 units away (2880 pixels) focuses on it, as Focus depth 6000 mm and Focus depth value 3 do.
$agree = @("depth $s/z_3d.raw", 'choice depthUnit Autograph 3D units', 'param depthSceneScale 2', 'camera focus 2880', 'choice focusFrom Camera', "render cam 0 $s/../effect_cam.raw",
    'choice focusFrom Depth', 'param focusDepth 6000', "render depth 0 $s/../effect_depth6000.raw", 'choice focusFrom Depth value', 'param focusDepthValue 3', "render value 0 $s/../effect_value.raw",
    'choice depthUnit m', 'choice depthEncoding Normalized, 0 near', 'param depthNear 0.5', 'param depthFar 50', 'param focusDepthValue 0.5', 'render norm 0 -')
$r = Job 'camera_agree' ($base + $agree) $ag
foreach ($pair in @(@('Camera', 6000), @('Depth value', 6000), @('Depth', 6000))) {
    if ($r.log -match "(?m)^focus frame 0: from $($pair[0]), depth ([0-9.e+]+) mm" -and [math]::Abs([double]$matches[1] - $pair[1]) -le 1e-6 * $pair[1]) { Ok "Focus from $($pair[0]): depth $($matches[1]) mm, the card's" } else { Fail "Focus from $($pair[0]) did not focus 6000 mm away" }
}
if ($r.log -match '(?m)^focus frame 0: from Depth value, depth 25250 mm') { Ok 'Focus depth value 0.5, normalized between 0.5 m and 50 m: 25250 mm' } else { Fail 'Focus depth value 0.5 normalized did not read 25250 mm' }
Compare-Frames (Join-Path $out 'effect_cam.raw') (Join-Path $out 'effect_depth6000.raw') '' 'focused by the camera against Focus depth 6000 mm' 1e-6 1e-6 | Out-Null
Compare-Frames (Join-Path $out 'effect_value.raw') (Join-Path $out 'effect_depth6000.raw') '' 'Focus depth value 3 units against Focus depth 6000 mm' 1e-6 1e-6 | Out-Null

Step "The camera's field of view reads a depth measured from the camera"
# The camera spans 2 atan(18 / 50) = 39.5977 degrees across a composition as wide as Source, the field of z_radial_3d.raw; the typed Camera FOV of 60 is not taken.
# Both are centred on the canonical origin, as Autograph's layer centred coordinates put them, since the camera's axis is the composition's centre.
$fov = @('choice camera Follow composition camera', 'param cameraFollowFNumber 0', 'camera compsize 960 540', 'camera focal 50', 'camera fov 39.5977 22.6199', 'camera filmback 36 20.25', 'camera fit OfxCameraFilmFitHorizontal',
    'choice depthUnit Autograph 3D units', 'param depthSceneScale 1', 'choice focusFrom Distance', 'param focusDistance 3000',
    "source $s/rgba.raw -480 -270", "depth $s/z_radial_3d.raw -480 -270", 'choice depthKind From the camera', 'param depthFov 60', "render radial 0 $s/../effect_camradial.raw",
    "depth $s/z_3d.raw -480 -270", 'choice depthKind Along the view axis', "render planar 0 $s/../effect_camplanar.raw",
    'choice depthUnit mm', 'choice depthFit Stretch to Source', "depth $s/z_radial_half_mm.raw", 'choice depthKind From the camera', "render radialhalf 0 $s/../effect_camradialhalf.raw",
    "depth $s/z_half_mm.raw", 'choice depthKind Along the view axis', "render planarhalf 0 $s/../effect_camplanarhalf.raw")
Job 'camera_fov' ($base + $fov) $ag | Out-Null
Compare-Frames (Join-Path $out 'effect_camradial.raw') (Join-Path $out 'effect_camplanar.raw') '' "distance from the camera read with the camera's field of view against the same depth along the axis" 1e-5 1e-5 | Out-Null
# The same at half the size stretched over Source: the camera's focal length in the Depth image's own (twice as wide) pixels.
Compare-Frames (Join-Path $out 'effect_camradialhalf.raw') (Join-Path $out 'effect_camplanarhalf.raw') '' "a half size Depth stretched over Source, from the camera against along the axis" 1e-5 1e-5 | Out-Null

Step 'No camera: the typed values, with a readable warning'
$none = @("depth $s/z_mm.raw", 'choice depthUnit mm', 'choice focusFrom Camera', 'choice camera Follow composition camera',
    'camera none', 'render none 0 -', 'expect-message the typed values are used', 'expect-message Focus from Camera',
    'camera default', 'render default 0 -', 'expect-message has no focus distance', 'expect-message has no f-stop', 'overlay 0', 'expect-overlay has no focus distance')
Job 'camera_none' ($base + $none) $ag | Out-Null
Job 'camera_other_host' ($base + @("depth $s/z_mm.raw", 'choice depthUnit mm', 'choice focusFrom Camera', 'render other 0 -', 'expect-message the host gives no composition camera')) | Out-Null

Step "Fit to the camera: a point's blur against the thin lens of the camera's focal length and f-stop"
# A point 0.5 m (35 mm) or 1 m (85 mm) away with the camera focused at 10 m and its field 36 mm across the composition; the lens is the 50 mm Double Gauss (f/2 wide open) fitted to the camera.
# The camera's thin lens blur diameter, in composition pixels (the layer is unscaled), is f / N * f * |1 / z - 1 / zf| * zf / (zf - f) * composition pixels / 36 mm.
#   - blur35, blur85: Source as wide as the composition (960); each frame is also rendered by lensed render with the patch the effect logged.
#   - blur35half: f/3.2, half the blur of blur35, measured on the pictures.
#   - blur35wide: the same 960 pixel Source in a 1920 pixel composition, so it spans half the camera's field and the blur in its pixels is twice blur35's.
#   - blur85open: f/1.4, which the lens cannot open to: drawn at f/2, as the same frame with the lens's own f/2, and the readout says so.
$blurs = @{}
foreach ($c in @(@('blur35', 500, 35, 1.6, 960), @('blur35half', 500, 35, 3.2, 960), @('blur35wide', 500, 35, 1.6, 1920), @('blur85', 1000, 85, 4, 960), @('blur85open', 1000, 85, 1.4, 960))) {
    $name = $c[0]; $z = [double]$c[1]; $fl = [double]$c[2]; $stop = [double]$c[3]; $comp = [int]$c[4]; $zf = 10000.0
    $hfov = 2 * [math]::Atan(18 / $fl) * 180 / [math]::PI
    $vfov = 2 * [math]::Atan(18 * ($comp * 9 / 16) / $comp / $fl) * 180 / [math]::PI
    $pdir = Join-Path $out $name
    Py @('point', (Join-Path $repo 'lenses\dgauss.50mm.json'), $pdir, '960', '540', "$z", "$zf") | Out-Host
    $p = Slash $pdir
    $lines = @("source $p/rgba.raw", "param rigFile $p/rig.json", 'param rigOverrides') + $plateOnly +
        @("depth $p/z_mm.raw", 'choice depthUnit mm', 'param depthSceneScale 1', 'choice focusFrom Camera', 'choice camera Follow composition camera', "camera compsize $comp $($comp * 9 / 16)",
          "camera focal $fl", "camera fstop $stop", "camera fov $hfov $vfov", 'camera filmback 36 20.25', 'camera fit OfxCameraFilmFitHorizontal', 'camera focus 9600', "render $name 0 $p/effect.raw", 'overlay 0')
    if ($name -eq 'blur85open') {
        # The same frame with the lens at its own f/2, the f-number followed no more.
        $lines += @('expect-overlay f/2 for the camera''s f/1.4', 'expect-overlay the lens opens only to f/2', 'expect-message the lens opens only to f/2',
            'param cameraFollowFNumber 0', 'param rig_iris_fNumber 2', 'changed rig_iris_fNumber', "render own 0 $p/effect_own.raw")
    }
    $r = Job "camera_$name" $lines $ag
    $expect = $fl / $stop * $fl * [math]::Abs(1 / $z - 1 / $zf) * $zf / ($zf - $fl) * $comp / 36
    $m = (Py @('blur', (Join-Path $pdir 'effect.raw'))) | ConvertFrom-Json
    $blurs[$name] = $m.momentDiameter
    $rel = ($m.momentDiameter - $expect) / $expect
    $line = "${name}: ${fl} mm f/${stop}, point at $z mm, $comp px composition: the traced bokeh is $([math]::Round($m.momentDiameter, 2)) px across (area $([math]::Round($m.areaDiameter, 2)) px), the camera's thin lens $([math]::Round($expect, 2)) px ({0:P1})" -f $rel
    if ($name -eq 'blur85open') {
        Write-Host "     $line; the lens cannot open that wide"
        Compare-Frames (Join-Path $pdir 'effect.raw') (Join-Path $pdir 'effect_own.raw') '' 'f/1.4 followed, drawn at the lens''s widest, against the lens at its own f/2' 1e-6 1e-5 | Out-Null
        continue
    }
    if ([math]::Abs($rel) -le 0.06) { Ok $line } else { Fail $line }
    if ($name -ne 'blur35' -and $name -ne 'blur85') { continue }
    if ($r.log -match '(?m)^patch frame 0: (.*)$') {
        $rigOut = Join-Path $pdir 'rig_effect.json'
        $patchFile = Join-Path $pdir 'patch.json'
        Set-Content -Encoding ascii $patchFile $matches[1].Trim()
        Py @('rig-patch', (Join-Path $pdir 'rig.json'), $rigOut, $patchFile) | Out-Host
        $refDir = Join-Path $pdir 'ref'
        Lensed @('render', '--rig', $rigOut, '--depth-layer', (Join-Path $pdir 'plate.exr'), '--depth-channel', 'Z', '--depth-unit', 'mm', '--emitter', '0,0,0,0', '--layers', 'plate', '--out', $refDir)
        $refPoint = Get-ChildItem $refDir -Filter '*_ghosts.exr' | Select-Object -First 1
        # The frame is black but for the bokeh, so its mean is small and the mean difference is measured against it at 1e-4.
        Compare-Frames (Join-Path $pdir 'effect.raw') $refPoint.FullName 'plate' "${fl} mm: the effect against lensed render of the rig it rendered" 1e-5 1e-4 | Out-Null
    } else { Fail "${fl} mm: no patch line in the log" }
}
foreach ($pair in @(@('blur35half', 'blur35', 0.5, 'f/3.2 against f/1.6'), @('blur35wide', 'blur35', 2.0, 'Source spanning half the composition against all of it'))) {
    $ratio = $blurs[$pair[0]] / $blurs[$pair[1]]
    $line = "$($pair[3]): the bokeh is {0:F3} times as wide, the camera's thin lens {1}" -f $ratio, $pair[2]
    if ([math]::Abs($ratio / $pair[2] - 1) -le 0.04) { Ok $line } else { Fail $line }
}

Step 'Alpha through the lens: an opaque layer stays opaque, a transparent one composites as the lens render of the picture over its background'
$matteDir = Join-Path $out 'matte'
Py @('matte', (Join-Path $repo 'lenses\dgauss.50mm.json'), $matteDir, '960', '540') | Out-Host
$md = Slash $matteDir
$composite = ($plateOnly | Where-Object { $_ -ne 'choice output plate' }) + @('choice output Composite', 'choice focusFrom Distance', 'param focusDistance 3000')
# The scene (fill on, a 0.9 m post against 25 m) with Sensor dust and Sensor response on: opaque, then with an empty square at the top left, at f/2 and f/5.6.
# An opaque Source keeps alpha 1; with the hole, every pixel 300 px or more from it stays within 1e-3 of 1, and neither dust nor the sensor response reaches the matte.
Py @('holed', (Join-Path $scene 'rgba.raw'), (Join-Path $scene 'rgba_holed.raw'), '64') | Out-Host
$sensorOn = @('param dustEnable 1', 'changed dustEnable', 'param sensorResponseEnable 1', 'changed sensorResponseEnable')
$lines = @("source $s/rgba.raw", "param rigFile $sceneRig", 'param rigOverrides') + $composite + $sensorOn + @("depth $s/z_mm.raw", 'choice depthUnit mm', 'choice alpha Through the lens',
    "render opaque 0 $md/opaque.raw rgba", "source $s/rgba_holed.raw", "render holed 0 $md/holed.raw rgba", 'param rig_iris_fNumber 5.6', 'changed rig_iris_fNumber', "render holed56 0 $md/holed56.raw rgba")
Job 'alpha_opaque' $lines $ag | Out-Null
foreach ($k in @('opaque', 'holed', 'holed56')) {
    $a = (Py @('alpha-min', (Join-Path $matteDir "$k.raw"), '300')) | ConvertFrom-Json
    $lowest = if ($k -eq 'opaque') { $a.min } else { $a.minRight }
    $line = "${k}: the lowest alpha {0} is {1:G6}, {2:P2} of the pixels below 0.999" -f $(if ($k -eq 'opaque') { 'anywhere' } else { '300 px or more from the hole' }), $lowest, $(if ($k -eq 'opaque') { $a.below } else { $a.belowRight })
    if ($lowest -ge 0.999) { Ok $line } else { Fail $line }
}
# A white and an orange soft disc, every pixel 1 m away (focus 3 m), with the lens's falloff (no vignetting compensation): C + (1 - A) 0.5 against the lens render of the picture composited over 0.5 first,
# whose background the lens's losses darken where the layer leaves it bare: R + 0.5 (1 - L) (1 - A), L the lens render of opaque white.
$ref = @("param rigFile $md/rig_plain.json", 'param rigOverrides') + $composite + @("depth $md/flat_mm.raw", 'choice depthUnit mm',
    "source $md/disc_rgba.raw", 'choice alpha Through the lens', "render discs 0 $md/discs.raw rgba", 'choice alpha Source', "source $md/disc_over.raw", "render over 0 $md/over.raw", "source $md/ones.raw", "render ones 0 $md/ones_out.raw")
Job 'alpha_reference' $ref $ag | Out-Null
$j = (Py @('alpha-reference', (Join-Path $matteDir 'discs.raw'), (Join-Path $matteDir 'over.raw'), (Join-Path $matteDir 'ones_out.raw'), '0.5')) | ConvertFrom-Json
$line = "two discs over grey, mean of the channels: largest difference {0:G3} (mean {1:G3}) against the lens render of the composited picture (one channel: {2:G3}, the lens's colour aberration); the lens loses up to {3:P1}; {4} pixels partly covered" -f $j.maxDiff, $j.meanDiff, $j.maxChannelDiff, $j.lensLossMax, $j.partial
if ($j.maxDiff -le 2e-3 -and $j.partial -gt 1000) { Ok $line } else { Fail $line }
# The white disc 1 m away over nothing at 3 m, from the scene's rig: over grey it stays between the grey and white with a soft edge, and the passes are reused.
# Its colour is the alpha times the lens's own losses (vignetting, which the scene's rig compensates), so colour and alpha differ by those, which are the colour's.
$lines = @("source $md/rgba.raw", "param rigFile $sceneRig", 'param rigOverrides') + $composite + @("depth $md/z_mm.raw", 'choice depthUnit mm',
    'choice alpha Through the lens', "render lens 0 $md/lens.raw rgba", 'render again 0 -', 'param exposure 1', 'render exposure 0 -', 'param exposure 0', 'choice alpha Source', "render source 0 $md/source.raw rgba")
$r = Job 'alpha' $lines $ag
$lens = (Py @('alpha-check', (Join-Path $matteDir 'lens.raw'), '0.5')) | ConvertFrom-Json
$src = (Py @('alpha-check', (Join-Path $matteDir 'source.raw'), '0.5')) | ConvertFrom-Json
$line = "white disc: over grey 0.5 from {1:G4} to {2:G4}, {3} pixels partly covered (the sharp matte: {4}); colour within {0:G3} of alpha" -f $lens.maxColourMinusAlpha, $lens.overMin, $lens.overMax, $lens.partial, $src.partial
if ($lens.overMin -ge 0.495 -and $lens.overMax -le 1.005 -and $lens.partial -ge 10 * $src.partial) { Ok $line } else { Fail $line }
Write-Host ("     Source's alpha, for comparison: colour within {0:G3} of alpha, over grey from {1:G4} to {2:G4}" -f $src.maxColourMinusAlpha, $src.overMin, $src.overMax)
$passes = ([regex]::Matches($r.log, '(?m)^alpha frame 0: imaged through the lens')).Count
$held = ([regex]::Matches($r.log, '(?m)^alpha frame 0: the last passes'' alpha, held')).Count
if ($passes -eq 1 -and $held -eq 2) { Ok 'the alpha passes ran once; the same frame again and an exposure edit took their alpha' } else { Fail "alpha passes $passes, held $held (want 1 and 2)" }
# The passes run before the colour, so the engine keeps the colour's depth plate: only the first of the four renders sets it.
$plates = @([regex]::Matches($r.log, '(?m)^depth frame 0: 1 layers of \d+ by \d+, (set|held)') | ForEach-Object { $_.Groups[1].Value })
$first = ($plates | Select-Object -First 3) -join ', '
if ($first -eq 'set, held, held') { Ok 'after the alpha passes the engine holds the colour: the depth plate was set, then held by the same frame again and by an exposure edit' } else { Fail "the depth plate in the first three renders: $first (want set, held, held)" }

Step 'Alpha through the lens: a layer of uniform alpha, a scaled layer, colour within its alpha, the opaque tolerance, and the resolution of matte and colour'
# Every row but the plate off (bloom, halation, and the sensor response act on bright light by thresholds: the colour's, not linear in it), the scene's depth edges (the 0.9 m post, fill on).
Py @('alpha-variants', $scene) | Out-Host
$alphaRows = ($plateOnly | Where-Object { $_ -ne 'choice output plate' }) + @('choice output Composite', 'choice focusFrom Distance', 'param focusDistance 3000')
$lines = @("param rigFile $sceneRig", 'param rigOverrides') + $alphaRows + @("depth $s/z_mm.raw", 'choice depthUnit mm', 'choice alpha Through the lens')
foreach ($k in @('rgba', 'rgba_a002', 'rgba_a05', 'rgba_var', 'rgba_var_half', 'rgba_bound', 'rgba_near1', 'rgba_hole4')) { $lines += @("source $s/$k.raw", "render $k 0 $s/../alpha2_$k.raw rgba") }
$r = Job 'alpha_second' $lines $ag
$o = Join-Path $out 'alpha2_rgba.raw'
# A layer of uniform alpha a comes out at a, with the opaque layer's colour times a: the passes and the colour go through one operator that images the layer as an opaque picture.
foreach ($pair in @(@('rgba_a002', 0.02), @('rgba_a05', 0.5))) {
    $j = (Py @('alpha-uniform', (Join-Path $out "alpha2_$($pair[0]).raw"), $o, "$($pair[1])")) | ConvertFrom-Json
    $line = "uniform alpha $($pair[1]): output alpha {0:G5} to {1:G5} times it; unpremultiplied colour within {2:G3} (mean {3:G3}) of the opaque layer's" -f $j.alphaMin, $j.alphaMax, $j.colourMaxRel, $j.colourMeanRel
    if ($j.alphaMin -ge 0.98 -and $j.alphaMax -le 1.02 -and $j.colourMaxRel -le 1e-3) { Ok $line } else { Fail $line }
}
$j = (Py @('alpha-scale', (Join-Path $out 'alpha2_rgba_var.raw'), (Join-Path $out 'alpha2_rgba_var_half.raw'), '0.5')) | ConvertFrom-Json
$line = "a varying alpha and its colour times 0.5: output alpha within {0:G3} of half, colour within {1:G3} of half (of its largest)" -f $j.alphaMaxDiff, $j.colourMaxRel
if ($j.alphaMaxDiff -le 1e-4 -and $j.colourMaxRel -le 1e-4) { Ok $line } else { Fail $line }
$j = (Py @('alpha-bound', (Join-Path $out 'alpha2_rgba_bound.raw'))) | ConvertFrom-Json
$line = "unpremultiplied colour at most 1 under a varying alpha: the colour exceeds its alpha by at most {0:G3}" -f $j.maxExcess
if ($j.maxExcess -le 1e-3) { Ok $line } else { Fail $line }
# Alpha within 1e-3 of 1 everywhere (one pixel at 0.999) keeps Source's alpha with no pass; a 4 by 4 empty square takes the passes.
$skips = ([regex]::Matches($r.log, '(?m)^alpha frame 0: Source is opaque everywhere')).Count
$passes = ([regex]::Matches($r.log, '(?m)^alpha frame 0: imaged through the lens')).Count
if ($skips -eq 2 -and $passes -eq 6) { Ok 'the opaque Source and the one with a pixel at alpha 0.999 took no pass; the six others, the 4 by 4 hole among them, did' } else { Fail "$skips Sources kept their alpha with no pass (want 2: opaque, one pixel at 0.999), $passes took the passes (want 6)" }

# A frame that does not fit at full resolution: the passes and the colour all at half (the memory share of the fallback check, tried around -Share).
$big = Join-Path $out 'scene1080'
if (-not (Test-Path (Join-Path $big 'rgba.raw'))) { Py @('scene', (Join-Path $repo 'lenses\dgauss.50mm.json'), $big, '1920', '1080') | Out-Host }
Py @('holed', (Join-Path $big 'rgba.raw'), (Join-Path $big 'rgba_holed.raw'), '64') | Out-Host
$b = Slash $big
$checked = $false
foreach ($tryShare in @(0, -0.01, 0.01, -0.02, 0.02 | ForEach-Object { [math]::Round($Share + $_, 3) })) {
    $lines = @("source $b/rgba_holed.raw", "depth $b/z_mm.raw", "param rigFile $b/rig.json", 'param rigOverrides', 'choice depthUnit mm') + $alphaRows +
        @('choice alpha Through the lens', "param memoryShare $tryShare", 'render big 0 -')
    $r = Job "alpha_half_$tryShare" $lines $ag
    if ($r.log -notmatch 'refused') { Write-Host "share ${tryShare}: nothing refused at full"; continue }
    $alphaRes = if ($r.log -match '(?m)^alpha frame 0: imaged through the lens in \d+ ms, at (\w+) resolution') { $matches[1] } else { 'none' }
    $colourRes = if ($r.log -match '(?m)^frame 0: depth of field \S+ \S+ \S+, blur (\w+)') { $matches[1] } else { 'none' }
    $line = "share ${tryShare}: a refusal at full resolution; the passes drawn at $alphaRes resolution, the colour at $colourRes"
    if ($alphaRes -eq 'half' -and $colourRes -eq 'half') { Ok $line } else { Fail $line }
    $checked = $true
    break
}
if (-not $checked) { Write-Host "skip the passes' half resolution: no share near $Share refused a full frame on this GPU" }

Step "Autograph's notifications for the new parameters, several edited in one turn"
$r = Job 'notes_phase3' @('choice camera Follow composition camera', 'choice focusFrom Camera', 'choice alpha Through the lens', 'param focusDepthValue 7', 'param cameraFollowFov 0',
    'changed camera', 'changed focusFrom', 'changed alpha', 'changed focusDepthValue', 'changed cameraFollowFov', 'burst', 'burst',
    'expect-param camera 1', 'expect-param focusFrom 5', 'expect-param alpha 1', 'expect-param focusDepthValue 7', 'expect-param cameraFollowFov 0', 'expect-param cameraFollowFNumber 1') $ag
if ($r.text -match 'PASS job') { Ok 'Autograph notifications: the camera, focus, and alpha parameters edited in one turn stay' }

Invoke-Phase4

if ($Plate -and $Rig) {
    Step "lensed render of $Plate"
    $big = Join-Path $out 'plate'
    Py @('split', $Plate, $big) | Out-Host
    $refBig = Join-Path $out 'ref_plate'
    Lensed @('render', '--rig', $Rig, '--depth-layer', $Plate, '--depth-channel', 'Z', '--depth-unit', 'mm', '--emitter', '0,0,0,0', '--layers', 'plate', '--out', $refBig)
    $refBigExr = Get-ChildItem $refBig -Filter '*_ghosts.exr' | Select-Object -First 1
    $b = Slash $big
    Job 'plate' (@("source $b/rgba.raw", "depth $b/z_mm.raw", "param rigFile $(Slash $Rig)", 'param rigOverrides', 'choice depthUnit mm') + $plateOnly + @("render plate 0 $b/effect.raw")) | Out-Null
    Compare-Frames (Join-Path $big 'effect.raw') $refBigExr.FullName 'plate' "effect against lensed render, $Plate" 1e-5 1e-5 | Out-Null
}

if ($failures) { Write-Host "plugins/ag/test.ps1: $failures failures"; exit 1 }
Write-Host 'plugins/ag/test.ps1: all checks passed'
