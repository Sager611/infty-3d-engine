// RGBA8 linear reflectance + relief. Explicit mip footprints for compute shading.
struct MaterialLevel {
  identity: vec4u, // material, layer, base bit + order<<8 + median height byte<<16, optional atlas columns/rows
  surface: vec4f, // metres/tile, relief metres, colour gain, unresolved roughness
  phase: vec4f,   // f64-origin fractions + exact packed 8-bit XYZ tile identities
  mean: vec4f,    // linear RGB/height mean; fine layers modulate around one
  border: vec4f, // atlas mortar RGB/height; absent for ordinary mirrored tiles
};
struct MaterialSurface {
  albedo: vec3f,
  normal: vec3f,
  roughness: f32,
  metallic: f32,
  occlusion: f32,
  brush_blend: f32,
};
struct MaterialTile {
  color: vec3f,
  gradient: vec2f,
  height: f32,
};
@group(0) @binding(6) var material_tiles: texture_2d_array<f32>;
@group(0) @binding(7) var material_sampler: sampler;
@group(0) @binding(8) var<storage, read> material_levels: array<MaterialLevel>;

fn material_diffuse_light(n: vec3f) -> vec3f {
  return vec3f(0.32+dot(n,vec3f(0.16,0.2,0.08)));
}
fn material_display(linear: vec3f) -> vec3f {
  let c=clamp(linear,vec3f(0.0),vec3f(1.0));
  return select(12.92*c,1.055*pow(c,vec3f(1.0/2.4))-vec3f(0.055),c>vec3f(0.0031308));
}
// Variance-preserving blend keeps relief contrast for any weights.
fn material_compensate(a: vec4f, b: vec4f, c: vec4f, mean: vec4f, w: vec3f) -> vec4f {
  let value=mean+((a-mean)*w.x+(b-mean)*w.y+(c-mean)*w.z)*inverseSqrt(dot(w,w));
  return vec4f(clamp(value.rgb,vec3f(0.0),vec3f(1.0)),value.a);
}
fn material_unit(v: vec3f, fallback: vec3f) -> vec3f {
  let square=dot(v,v);
  if (square<1e-20) { return fallback; }
  return v*inverseSqrt(square);
}
fn material_hash(cell: vec2f, seed: u32) -> u32 {
  let c=vec2u(fract(cell/256.0)*256.0);
  var h=(c.x*0x8da6b343u)^(c.y*0xd8163841u)^seed;
  h=(h^(h>>16u))*0x7feb352du;
  h=(h^(h>>15u))*0x846ca68bu;
  return h^(h>>16u);
}
fn material_random(cell: vec2f, seed: u32) -> f32 {
  return f32(material_hash(cell,seed)>>8u)/16777216.0;
}
fn material_sample(uv:vec2f,layer:i32,level:f32)->vec4f {
  return textureSampleLevel(material_tiles,material_sampler,uv,layer,clamp(level,0.0,9.0));
}
fn material_mirror_uv(uv:vec2f,origin:vec2f)->vec2f {
  // Keep precise fractions separate from cell identity; address mode supplies reflection.
  return fract(uv)+2.0*fract((floor(uv)+origin)*0.5);
}
fn material_shift(vertex:vec2f,seed:u32)->vec2f {
  let h=material_hash(vertex,seed);
  return vec2f(vec2u(h,h>>16u)&vec2u(65535u))/32768.0;
}
fn material_mirrored(uv: vec2f, origin: vec2f, layer: i32, lod: f32) -> vec4f {
  return material_sample(material_mirror_uv(uv,origin),layer,lod);
}
struct MaterialAtlas {uv:vec2f,local:vec2f,grid:vec2f,cell:vec2f,flip:vec2<bool>};
fn material_atlas(uv:vec2f,origin:vec2f,level:MaterialLevel)->MaterialAtlas {
  let grid=vec2f(f32(level.identity.w&65535u),f32(level.identity.w>>16u));
  let world=(uv+origin)*grid;let row=floor(world.y);
  let bond=vec2f(world.x+fract(row*0.5),world.y);
  let cell=floor(bond);let local=fract(bond);
  let seed=material_hash(cell,level.identity.y+571u);
  let chosen=seed%u32(grid.x*grid.y);
  let face=vec2f(f32(chosen%u32(grid.x)),f32(chosen/u32(grid.x)));
  let flip=vec2<bool>((seed&256u)!=0u,(seed&512u)!=0u);
  return MaterialAtlas((face+select(local,1.0-local,flip))/grid,local,grid,cell,flip);
}
fn material_value(uv: vec2f, origin: vec2f, level: MaterialLevel, lod: f32) -> vec4f {
  let layer=i32(level.identity.y);
  if (level.identity.w!=0u) {
    let mapped=material_atlas(uv,origin,level);
    var value=material_sample(mapped.uv,layer,lod);
    value=vec4f(value.rgb*(1.0+(material_random(mapped.cell,91u)-0.5)*0.24*smoothstep(0.2,0.6,value.a)),value.a);
    let distance=min(mapped.local,1.0-mapped.local)/(exp2(lod)*mapped.grid/512.0);
    value=mix(level.border,value,smoothstep(0.0,1.0,min(distance.x,distance.y)));
    return mix(value,level.mean,smoothstep(4.0,8.0,lod));
  }
  let g=material_grid(uv,origin,level);
  return material_compensate(material_mirrored(g.a,origin,layer,lod),material_mirrored(g.b,origin,layer,lod),material_mirrored(g.c,origin,layer,lod),level.mean,g.w);
}
struct MaterialGrid {a:vec2f,b:vec2f,c:vec2f,w:vec3f};
// Half-tile triangle-grid vertices pick random offsets; cubed weights keep patches crisp: no period or mirror axis shows.
fn material_grid(uv:vec2f,origin:vec2f,level:MaterialLevel)->MaterialGrid {
  let grid=(uv+origin)*2.0;let cell=floor(grid);let f=grid-cell;let upper=f.x+f.y>1.0;
  let w=select(vec3f(1.0-f.x-f.y,f.x,f.y),vec3f(f.x+f.y-1.0,1.0-f.y,1.0-f.x),upper);
  let seed=level.identity.y+317u;
  return MaterialGrid(uv+material_shift(cell+f32(upper),seed),uv+material_shift(cell+vec2f(1.0,0.0),seed),uv+material_shift(cell+vec2f(0.0,1.0),seed),w*w*w);
}
// Texels to the threshold crossing along +u,−u,+v,−v (quarter-texel bytes); mirrored copies swap each pair.
fn material_swap(runs:vec4f,mirror:vec2<bool>)->vec4f {
  let r=runs*63.75;return vec4f(select(r.xy,r.yx,mirror.x),select(r.zw,r.wz,mirror.y));
}
// Precomputed runs at uv for a groove or top point, mapped like material_value.
fn material_runs(uv:vec2f,origin:vec2f,level:MaterialLevel,lod:f32,top:bool)->vec4f {
  let layer=i32(level.identity.y+textureNumLayers(material_tiles)/3u*(1u+u32(top)));
  if(level.identity.w!=0u){let m=material_atlas(uv,origin,level);return material_swap(material_sample(m.uv,layer,lod),m.flip);}
  let g=material_grid(uv,origin,level);
  let a=material_mirror_uv(g.a,origin);let b=material_mirror_uv(g.b,origin);let c=material_mirror_uv(g.c,origin);
  return (material_swap(material_sample(a,layer,lod),a>=vec2f(1.0))*g.w.x+material_swap(material_sample(b,layer,lod),b>=vec2f(1.0))*g.w.y
    +material_swap(material_sample(c,layer,lod),c>=vec2f(1.0))*g.w.z)/(g.w.x+g.w.y+g.w.z);
}
// World distance along t (texels per world unit) to the nearest axis run's contour, exact for axis-aligned walls (at
// most 1000), and how much longer that wall's ramp runs along t than across it (1 to 64).
fn material_reach(runs:vec4f,t:vec2f)->vec2f {
  let d=max(vec2f(select(runs.y,runs.x,t.x>=0.0),select(runs.w,runs.z,t.y>=0.0)),vec2f(1e-3));let rate=abs(t)/d;
  let along=length(t);let across=select(abs(t.y),abs(t.x),rate.x>=rate.y);
  return vec2f(1.0/max(max(rate.x,rate.y),1e-3),max(along/max(max(across,along/64.0),1e-30),1.0));
}
// Zero keeps raw height differentials; one limits byte noise in shading normals.
fn material_tile(uv: vec2f, origin: vec2f, level: MaterialLevel, lod: f32, normal_filter:f32) -> MaterialTile {
  let edge=f32(textureDimensions(material_tiles,0).x);
  let support=surface_slope_step(exp2(lod)/edge,normal_filter*sqrt(2.0)*level.surface.y/(255.0*level.surface.x));
  let gradient_lod=select(lod,max(lod,min(9.0,log2(support*edge))),normal_filter>0.0);
  let step=exp2(gradient_lod)/edge;
  let dx=vec2f(step,0.0);let dy=vec2f(0.0,step);
  let points=array(uv,uv+dx,uv-dx,uv+dy,uv-dy);
  var samples:array<vec4f,5>;
  for(var i=0u;i<5u;i++){
    samples[i]=material_value(points[i],origin,level,select(gradient_lod,lod,i==0u));
  }
  let center=samples[0];
  return MaterialTile(center.rgb,vec2f(samples[1].a-samples[2].a,samples[3].a-samples[4].a)/(2.0*step),center.a);
}
struct MaterialCoords {uv:vec3f,cells:vec3f};
fn material_coords(level:MaterialLevel,delta:vec3f)->MaterialCoords {
  // delta is already object-local, not a camera-to-hit offset.
  return MaterialCoords(delta/level.surface.x,vec3f(0.0));
}
fn material_weights(n:vec3f)->vec3f {
  let projection=pow(abs(n),vec3f(8.0));
  return projection/(projection.x+projection.y+projection.z);
}
fn material_lod(footprint:f32,extent:f32)->f32 {
  return clamp(log2(max(1e-30,footprint)*512.0/extent),0.0,9.0);
}
fn material_visible(lod:f32)->f32 {return 1.0-smoothstep(4.0,8.0,lod);}
// Material-wide data generated from the Rust material table; rise: metres any layered relief rises above the carrier
// (0 for field relief, which keeps its witness rule).
struct MaterialSpec {roughness:f32,metallic:f32,occlusion:f32,rise:f32};
fn material_spec(material:u32)->MaterialSpec {
  switch material {
    // @material-specs
    default:{return MaterialSpec(0.5,0.0,0.0,0.0);}
  }
}
// Generated from material data: relief carved below the carrier; relief, coverage and colour from the surface heightfield.
const MATERIAL_CARVE=0u;
const MATERIAL_ORDERS=0u;
fn material_axes(axis:u32)->vec2u {return vec2u(select(0u,1u,axis==0u),select(2u,1u,axis==2u));}
fn material_field(material:f32)->bool {return false/*@material-field*/;}
fn material_first(material:u32)->u32 {return 0u/*@material-first*/;}
struct MaterialLayers {base:vec3f,modulation:vec3f,gradient:vec3f,variance:f32,occlusion:f32};
fn material_layer(input:MaterialLayers,index:u32,material:u32,delta:vec3f,weights:vec3f,footprint:f32,normal_filter:f32)->MaterialLayers {
  var state=input;
  if(index>=arrayLength(&material_levels)){return state;}
  let level=material_levels[index];if(level.identity.x!=material){return state;}
  let extent=level.surface.x;let lod=material_lod(footprint,extent);
  let base_order=(level.identity.z&1u)!=0u;let visible=material_visible(lod);
  state.variance+=level.surface.w*(1.0-visible);
  if(base_order&&lod>=9.0){state.base=level.mean.rgb;return state;}
  if(!base_order&&visible==0.0){return state;}
  let coords=material_coords(level,delta);let p=coords.uv;let cells=coords.cells;
  var color=vec3f(0.0);var height=0.0;var slope=vec3f(0.0);
  // One sampling site avoids multiplying the full texture helper graph per axis.
  for(var axis=0u;axis<3u;axis++){
    let w=weights[axis];if(!(w>0.0)){continue;}
    let a=material_axes(axis);
    let q=material_tile(vec2f(p[a.x],p[a.y]),vec2f(cells[a.x],cells[a.y]),level,lod,normal_filter);
    var gradient=vec3f(0.0);gradient[a.x]=q.gradient.x;gradient[a.y]=q.gradient.y;
    color+=q.color*w;height+=q.height*w;slope+=gradient*w;
  }
  if(base_order){state.base=color;}
  else{state.modulation*=mix(vec3f(1.0),color/max(level.mean.rgb,vec3f(1.0/255.0)),level.surface.z*visible);}
  state.gradient+=slope*(level.surface.y/extent)*visible;
  if(!base_order){state.occlusion*=mix(1.0,0.08+0.92*smoothstep(0.12,0.56,height),visible*material_spec(material).occlusion);}
  return state;
}
fn material_layers(material:u32,delta:vec3f,n:vec3f,footprint:f32,normal_filter:f32)->MaterialLayers {
  let weights=material_weights(n);let roughness=material_spec(material).roughness;
  var state=MaterialLayers(vec3f(0.5),vec3f(1.0),vec3f(0.0),roughness*roughness,1.0);
  let first=material_first(material);
  for(var order=0u;order<MATERIAL_ORDERS;order++){
    state=material_layer(state,first+order,material,delta,weights,footprint,normal_filter);
  }
  return state;
}
fn layered_material(material:u32,delta:vec3f,normal:vec3f,footprint:f32)->MaterialSurface {
  let n=material_unit(normal,vec3f(0.0,1.0,0.0));
  let state=material_layers(material,delta,n,footprint,1.0);
  let tangent=state.gradient-n*dot(n,state.gradient);
  let bumped=material_unit(n-tangent/max(1.0,length(tangent)/2.0),n);
  return MaterialSurface(clamp(state.base*state.modulation,vec3f(0.004),vec3f(0.98)),bumped,
    clamp(sqrt(state.variance),0.05,0.98),material_spec(material).metallic,state.occlusion,material_weights(n).z);
}

// Analytic studio lobes/ground, not a photographed environment or area-light integral.
fn material_environment(surface: MaterialSurface, v: vec3f) -> vec3f {
  let n=surface.normal;let r=reflect(-v,n);
  let a=normalize(vec3f(-0.6,0.7,1.0));let b=normalize(vec3f(1.0,0.2,0.3));
  let c=normalize(vec3f(-0.2,1.0,-0.7));
  let studio=0.7*max(0.0,dot(n,a))*material_response(surface,v,a,0.03)
    +0.42*max(0.0,dot(n,b))*material_response(surface,v,b,0.03)
    +0.35*max(0.0,dot(n,c))*material_response(surface,v,c,0.03);
  return mix(vec3f(0.06,0.055,0.045),vec3f(0.28,0.32,0.39),smoothstep(-0.3,0.8,r.y))
    +vec3f(studio);
}
fn material_lobe(n: vec3f, v: vec3f, l: vec3f, h: vec3f, roughness: f32, anisotropy: f32, axis: vec3f, spread: f32) -> f32 {
  let projected=axis-n*dot(axis,n);
  let strength=anisotropy*smoothstep(0.0,0.01,dot(projected,projected));
  let tangent=material_unit(projected,vec3f(1.0,0.0,0.0));
  let bitangent=cross(n,tangent);
  let aspect=sqrt(1.0-0.9*strength);
  let intrinsic=roughness*roughness*vec2f(aspect,1.0/aspect);
  let alpha=max(vec2f(0.025),sqrt(intrinsic*intrinsic+vec2f(spread*spread)));
  let nh=max(0.0,dot(n,h));let nv=max(0.0001,dot(n,v));let nl=max(0.0,dot(n,l));
  let ellipse=vec3f(dot(h,tangent)/alpha.x,dot(h,bitangent)/alpha.y,nh);
  let denominator=dot(ellipse,ellipse);
  let distribution=1.0/(PI*alpha.x*alpha.y*denominator*denominator);
  let view=nl*length(vec3f(alpha.x*dot(v,tangent),alpha.y*dot(v,bitangent),nv));
  let light=nv*length(vec3f(alpha.x*dot(l,tangent),alpha.y*dot(l,bitangent),nl));
  return 0.5*distribution/max(0.0001,view+light);
}
fn material_response(surface: MaterialSurface, v: vec3f, l: vec3f, spread: f32) -> f32 {
  let n=surface.normal;let h=material_unit(v+l,n);
  let a=material_lobe(n,v,l,h,surface.roughness,0.6*surface.metallic,vec3f(0.0,0.0,1.0),spread);
  if (surface.metallic<0.5) { return a; }
  return mix(a,material_lobe(n,v,l,h,surface.roughness,0.6,vec3f(0.0,1.0,0.0),spread),surface.brush_blend);
}
fn material_shade(surface: MaterialSurface, p: vec3f, ray: vec3f, light: vec3f, shadow: f32) -> vec3f {
  let n=surface.normal;
  let v=-ray;
  let l=material_unit(light-p,n);
  let h=material_unit(v+l,n);
  let nv=max(0.0001,dot(n,v));
  let nl=max(0.0,dot(n,l));
  let vh=max(0.0,dot(v,h));
  let f0=mix(vec3f(0.04),surface.albedo,surface.metallic);
  let fresnel=f0+(vec3f(1.0)-f0)*pow(1.0-vh,5.0);
  let specular=fresnel*material_response(surface,v,l,0.0);
  let diffuse=(vec3f(1.0)-fresnel)*(1.0-surface.metallic)*surface.albedo/PI;
  let direct=(diffuse+specular)*vec3f(3.2,3.05,2.85)*nl*shadow*surface.occlusion;
  let reflected=material_environment(surface,v);
  let environment_fresnel=f0+(vec3f(1.0)-f0)*pow(1.0-nv,5.0);
  let ambient=(reflected*environment_fresnel
    + material_diffuse_light(n)*(1.0-surface.metallic)*surface.albedo)*surface.occlusion;
  let color=direct+ambient;
  return material_display((color*(2.51*color+vec3f(0.03)))/
    (color*(2.43*color+vec3f(0.59))+vec3f(0.14)));
}
