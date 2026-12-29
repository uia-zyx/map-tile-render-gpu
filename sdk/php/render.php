<?php
declare(strict_types=1);
require __DIR__ . '/NativeRenderer.php';
use RustMap\NativeRenderer;
use RustMap\NativeError;

if ($argc !== 3) { throw new RuntimeException('usage: php render.php <fixture.json> <output-prefix>'); }
$fixture = json_decode(file_get_contents($argv[1]), true, 512, JSON_THROW_ON_ERROR);
function populated(NativeRenderer $renderer, array $fixture): array {
    $layers = [];
    foreach ($fixture['layers'] as $layer) {
        $scene = $renderer->loadGeoJSON($layer['geojson']);
        unset($layer['geojson']);
        $layers[] = ['scene' => $scene] + $layer;
    }
    return $layers;
}
function expect_error(callable $call): void {
    try { $call(); }
    catch (NativeError $error) {
        if ($error->getMessage() === '') { throw new RuntimeException('Missing native message'); }
        return;
    }
    throw new RuntimeException('Expected native error');
}
$a = new NativeRenderer();
$b = new NativeRenderer();
try {
    $layers = populated($a, $fixture);
    $png = $a->renderPNG(0,0,0,$layers);
    $rgba = $a->renderRGBA(0,0,0,$layers);
    if (strlen($rgba) !== 256 * 256 * 4 || !str_starts_with($png, "\x89PNG\r\n\x1a\n")) {
        throw new RuntimeException('Invalid native output');
    }
    if ($png !== $a->renderPNG(0,0,0,$layers)) { throw new RuntimeException('Non-deterministic native render'); }
    expect_error(fn() => $b->renderPNG(0,0,0,$layers));
    expect_error(fn() => $a->loadGeoJSON('invalid'));
    expect_error(fn() => $a->renderPNG(23,0,0,$layers));
    expect_error(fn() => $a->renderPNG(0,0,0,[['scene'=>$layers[0]['scene'],'style'=>['radius'=>-1]]]));
    $layersB = populated($b, $fixture);
    if ($png !== $b->renderPNG(0,0,0,$layersB)) { throw new RuntimeException('Context-dependent output'); }
    $a->unload($layers[0]['scene']);
    expect_error(fn() => $a->renderPNG(0,0,0,$layers));
    expect_error(fn() => $a->unload($layers[0]['scene']));
    file_put_contents($argv[2].'.png',$png);
    file_put_contents($argv[2].'.rgba',$rgba);
} finally {
    $a->close();
    $b->close();
}
expect_error(fn() => $a->renderPNG(0,0,0,$layers));
echo "PHP_NATIVE_SDK_OK\n";

$rasterPath = getenv('RUSTMAP_RASTER_FIXTURE');
if ($rasterPath) {
    $local = new NativeRenderer();
    try {
        $raster = $local->loadRasterFile($rasterPath);
        $scene = $local->loadGeoJSON('{"type":"Point","coordinates":[37.62,54.19]}');
        $layers=[['scene'=>$raster,'opacity'=>0.9],['scene'=>$scene,'style'=>['point'=>[1,0,0,1],'radius'=>8]]];
        $png=$local->renderPNG(12,2476,1311,$layers);
        $rgba=$local->renderRGBA(12,2476,1311,$layers);
        expect_error(fn()=>$local->renderPNG(12,2476,1311,[['scene'=>$raster,'style'=>['radius'=>1]]]));
        expect_error(fn()=>$local->loadRasterFile($rasterPath.'.missing'));
        $local->unload($raster);
        expect_error(fn()=>$local->renderPNG(12,2476,1311,$layers));
        file_put_contents($argv[2].'.raster.png',$png);
        file_put_contents($argv[2].'.raster.rgba',$rgba);
    } finally { $local->close(); }
    echo "PHP_NATIVE_GDAL_HYBRID_OK\n";
}

$dsn = getenv('RUSTMAP_POSTGIS_DSN');
if ($dsn) {
    $spec=json_decode(file_get_contents(dirname($argv[1]).'/postgis_fixture.json'),true,512,JSON_THROW_ON_ERROR);
    $style=json_decode(file_get_contents(dirname($argv[1]).'/postgis_style.json'),true,512,JSON_THROW_ON_ERROR);
    $local=new NativeRenderer();
    try {
        $source=$local->loadPostGIS($dsn,$spec);
        $layers=[['scene'=>$source,'style'=>$style]];
        $png=$local->renderPNG(12,2476,1311,$layers);
        $rgba=$local->renderRGBA(12,2476,1311,$layers);
        if ($png!==$local->renderPNG(12,2476,1311,$layers)) { throw new RuntimeException('Snapshot drift'); }
        $z22=$local->renderPNG(22,2535456,1342939,$layers);
        $style['point']=[0.1,0.2,0.9,1];
        $repaint=$local->renderPNG(12,2476,1311,[['scene'=>$source,'style'=>$style]]);
        if ($png===$repaint || strlen($rgba)!==256*256*4) { throw new RuntimeException('Snapshot restyle failed'); }
        expect_error(fn()=>$local->renderPNG(0,0,0,$layers));
        expect_error(fn()=>$local->loadPostGIS($dsn,array_replace($spec,['schema'=>'pg_catalog'])));
        expect_error(fn()=>$local->loadPostGIS($dsn,array_replace($spec,['filter'=>['op'=>'eq','column'=>'doesnotexist','value'=>'1']])));
        try {
            $local->loadPostGIS('password=SDK_SECRET_MUST_NOT_LEAK bogus_key=1',$spec);
            throw new RuntimeException('Invalid connection accepted');
        } catch (NativeError $error) {
            if (str_contains($error->getMessage(),'SDK_SECRET_MUST_NOT_LEAK')) { throw new RuntimeException('Credential text leaked'); }
        }
        $local->unload($source);
        expect_error(fn()=>$local->renderPNG(12,2476,1311,$layers));
        file_put_contents($argv[2].'.postgis.png',$png);
        file_put_contents($argv[2].'.postgis.rgba',$rgba);
        file_put_contents($argv[2].'.postgis.z22.png',$z22);
        file_put_contents($argv[2].'.postgis.repaint.png',$repaint);
    } finally { $local->close(); }
    echo "PHP_NATIVE_POSTGIS_SNAPSHOT_OK\n";
}
