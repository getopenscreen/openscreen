// RGBA composee -> plans Y / U / V, sur le GPU.
//
// POURQUOI. Le chemin Linux relisait le RT en RGBA (8,3 Mo par frame en 1080p)
// puis convertissait en YUV420P sur le CPU avec `sws_scale`, mono-thread.
// Mesure sur un export S4 de 3600 frames : relecture 22,4 s, sws_scale 12,2 s.
// Convertir avant la relecture divise le volume relu par 2,67 (8,3 Mo -> 3,1 Mo)
// et fait disparaitre sws_scale.
//
// COEFFICIENTS. BT.709, plage limitee (Y 16-235, C 16-240) — parite exacte avec
// `shaders.hlsl` (Windows) et `shaders.metal` (macOS).
// `pipeline_linux.rs` etiquette la sortie en `AVCOL_SPC_BT709` + `AVCOL_RANGE_MPEG`.

@group(0) @binding(0) var tex:  texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// Meme triangle plein ecran que `blur.wgsl::vs_fullscreen`, meme orientation :
// une passe unique ne pardonne pas une erreur de sens (cf. la note la-bas).
@vertex
fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {
    let pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    let p = pos[vid];
    var o: VsOut;
    o.pos = vec4<f32>(p, 0.0, 1.0);
    o.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return o;
}

fn luma709(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Y pleine resolution. 16 + 219*Y', normalise sur 255 pour un R8Unorm.
@fragment
fn fs_y(i: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv).rgb;
    let y = (16.0 + 219.0 * luma709(c)) / 255.0;
    return vec4<f32>(y, 0.0, 0.0, 1.0);
}

// U et V en demi-resolution. Le sampler est LINEAIRE et la cible fait la moitie
// de la source, donc echantillonner au centre du texel de sortie moyenne
// exactement le bloc 2x2 correspondant — le meme sous-echantillonnage que fait
// sws pour du 4:2:0, sans boucle de taps.
@fragment
fn fs_u(i: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv).rgb;
    let yp = luma709(c);
    let u = (128.0 + 224.0 * ((c.b - yp) / 1.8556)) / 255.0;
    return vec4<f32>(u, 0.0, 0.0, 1.0);
}

@fragment
fn fs_v(i: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv).rgb;
    let yp = luma709(c);
    let v = (128.0 + 224.0 * ((c.r - yp) / 1.5748)) / 255.0;
    return vec4<f32>(v, 0.0, 0.0, 1.0);
}

// U ET V ENTRELACES, pour NV12. Meme mathematique et meme sous-echantillonnage
// que `fs_u`/`fs_v` : seule la destination change, un unique plan `Rg8Unorm` au
// lieu de deux plans `R8Unorm`.
//
// POURQUOI LES DEUX EXISTENT. `libopenh264` n'accepte que du YUV420P planaire
// (verifie : ses `pix_fmts` sont yuv420p/yuvj420p), tandis que VAAPI encode
// depuis du NV12. Le format n'est donc pas un gout mais une consequence de
// l'encodeur qui va consommer la frame, et le compositeur doit savoir produire
// les deux.
@fragment
fn fs_uv(i: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv).rgb;
    let yp = luma709(c);
    let u = (128.0 + 224.0 * ((c.b - yp) / 1.8556)) / 255.0;
    let v = (128.0 + 224.0 * ((c.r - yp) / 1.5748)) / 255.0;
    return vec4<f32>(u, v, 0.0, 1.0);
}
