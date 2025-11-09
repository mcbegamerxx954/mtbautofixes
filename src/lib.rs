use materialbin::CompiledMaterialDefinition;
use materialbin::MinecraftVersion;
use materialbin::bgfx_shader::BgfxShader;
use materialbin::pass::ShaderStage;
use memchr::memmem::Finder;
use scroll::Pread;

pub struct AutoFixer<'a> {
    pub from_versions: &'a [MinecraftVersion],
    pub version: MinecraftVersion,
    pub fix_dithering: bool,
    pub fix_samplers: bool,
}
impl<'a> AutoFixer<'a> {
    pub fn new(
        from_versions: &'a [MinecraftVersion],
        version: MinecraftVersion,
        fix_dithering: bool,
        fix_samplers: bool,
    ) -> Self {
        Self {
            from_versions,
            version,
            fix_dithering,
            fix_samplers,
        }
    }
    pub fn from_version(version: MinecraftVersion) -> Self {
        Self {
            from_versions: &materialbin::ALL_VERSIONS,
            version,
            fix_dithering: false,
            fix_samplers: true,
        }
    }
    /// Take a sample from a vanilla RenderChunk and guess the versiin
    /// Useful for mods like mbl2
    pub fn from_sample(materialbin: &[u8]) -> Option<Self> {
        let mut fix_dithering = false;
        let mut mversion = None;
        for version in materialbin::ALL_VERSIONS.into_iter().rev() {
            if let Ok(_shader) = materialbin.pread_with::<CompiledMaterialDefinition>(0, version) {
                if memchr::memmem::find(&materialbin, b"v_dithering").is_some() {
                    fix_dithering = true;
                }
                mversion = Some(version);
            };
        }
        Some(Self {
            from_versions: &materialbin::ALL_VERSIONS,
            version: mversion?,
            fix_dithering,
            fix_samplers: true,
        })
    }

    pub fn process_material(&self, data: &[u8]) -> Option<Vec<u8>> {
        for version in self.from_versions.iter() {
            let version = *version;
            let mut material: CompiledMaterialDefinition = match data.pread_with(0, version) {
                Ok(data) => data,
                Err(_e) => {
                    //                log::trace!("[version] Parsing failed: {e}");
                    continue;
                }
            };
            let needs_lightmap_fix = version != MinecraftVersion::V1_21_110
                && (material.name == "RenderChunk" || material.name == "RenderChunkPrepass")
                && self.fix_dithering;
            let needs_sampler_fix = material.name == "RenderChunk"
                && self.version >= MinecraftVersion::V1_20_80
                && version <= MinecraftVersion::V1_19_60
                && self.fix_samplers;
            // Prevent some work
            if version == self.version && !needs_lightmap_fix && !needs_sampler_fix {
                // log::info!("Did not fix mtbin, mtversion: {version}");
                return None;
            }
            if needs_lightmap_fix {
                handle_lightmaps(&mut material);
                // log::warn!("Had to fix lightmaps for RenderChunk");
            }
            if needs_sampler_fix {
                handle_samplers(&mut material);
            }
            let mut output = Vec::with_capacity(data.len());
            if let Err(_e) = material.write(&mut output, self.version) {
                // log::trace!("[version] Write error: {e}");
                return None;
            }
            return Some(output);
        }

        None
    }
}

fn handle_lightmaps(materialbin: &mut CompiledMaterialDefinition) {
    let finder = Finder::new(b"void main");
    // very bad code please help
    let finder1 = Finder::new(b"v_lightmapUV = a_texcoord1;");
    let finder2 = Finder::new(b"v_lightmapUV=a_texcoord1;");
    let finder3 = Finder::new(b"#define a_texcoord1 ");
    let replace_with = b"
#define a_texcoord1 vec2(fract(a_texcoord1.x*15.9375)+0.0001,floor(a_texcoord1.x*15.9375)*0.0625+0.0001)
void main";
    for (_, pass) in &mut materialbin.passes {
        for variants in &mut pass.variants {
            for (stage, code) in &mut variants.shader_codes {
                if stage.stage == ShaderStage::Vertex {
                    let blob = &mut code.bgfx_shader_data;
                    let Ok(mut bgfx) = blob.pread::<BgfxShader>(0) else {
                        continue;
                    };
                    if finder3.find(&bgfx.code).is_some()
                        || (finder1.find(&bgfx.code).is_none()
                            && finder2.find(&bgfx.code).is_none())
                    {
                        continue;
                    };
                    replace_bytes(&mut bgfx.code, &finder, b"void main", replace_with);

                    blob.clear();
                    let _unused = bgfx.write(blob);
                }
            }
        }
    }
}
// fn cmp_ign_whitespace(str1: &str, str2: &str) -> bool {
//     str1.chars().filter(|c| !c.is_whitespace()).eq(str2.chars())
// }
fn handle_samplers(materialbin: &mut CompiledMaterialDefinition) {
    let pattern = b"void main ()";
    let replace_with = b"
#if __VERSION__ >= 300
 #define texture(tex,uv) textureLod(tex,uv,0.0)
#else
 #define texture2D(tex,uv) texture2DLod(tex,uv,0.0)
#endif
void main ()";
    let finder = Finder::new(pattern);
    for (_passes, pass) in &mut materialbin.passes {
        if _passes == "AlphaTest" || _passes == "Opaque" {
            for variants in &mut pass.variants {
                for (stage, code) in &mut variants.shader_codes {
                    if stage.stage == ShaderStage::Fragment && stage.platform_name == "ESSL_100" {
                        // log::info!("handle_samplers");
                        let mut bgfx: BgfxShader = code.bgfx_shader_data.pread(0).unwrap();
                        replace_bytes(&mut bgfx.code, &finder, pattern, replace_with);
                        code.bgfx_shader_data.clear();
                        bgfx.write(&mut code.bgfx_shader_data).unwrap();
                    }
                }
            }
        }
    }
}

fn replace_bytes(codebuf: &mut Vec<u8>, finder: &Finder, pattern: &[u8], replace_with: &[u8]) {
    let sus = match finder.find(codebuf) {
        Some(yay) => yay,
        None => {
            println!("oops");
            return;
        }
    };
    codebuf.splice(sus..sus + pattern.len(), replace_with.iter().cloned());
}
