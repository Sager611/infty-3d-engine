// Main camera and compute render entry point.
@group(0) @binding(5) var<storage, read> scene_objects: array<SceneObject>;

fn empty_sample() -> SceneSample {
  return SceneSample(
    Query(false, 0.0, 0.0, vec3f(0.0), vec3f(0.0, 1.0, 0.0), vec2f(0.0)),
    vec3f(0.0), 0u, 0u, 0.0, 0.0, 2u,Pending(0.0,false),0.0,0u
  );
}

// Nodes are threaded: a rejected branch jumps to its escape index.
fn branch_intersects(node: SceneObject, o: vec3f, d: vec3f, padding: f32) -> bool {
  let rounding = 8.0 * EPS * max(1.0, max(length(node.position_size.xyz), length(node.params.xyz)));
  if(!fi_finite(rounding)||!fi_finite(padding)){return true;}
  let lo = node.position_size.xyz - vec3f(padding + rounding);
  let hi = node.params.xyz + vec3f(padding + rounding);
  var near = 0.0;
  var far=0.0;var bounded=false;
  for (var axis = 0u; axis < 3u; axis++) {
    if (d[axis] == 0.0) {
      if (o[axis] < lo[axis] || o[axis] > hi[axis]) { return false; }
    } else {
      let a = (lo[axis] - o[axis]) / d[axis];
      let b = (hi[axis] - o[axis]) / d[axis];
      if(!fi_finite(a)||!fi_finite(b)){return true;}
      near=max(near,min(a,b));
      let endpoint=max(a,b);if(!bounded||endpoint<far){far=endpoint;}bounded=true;
    }
  }
  return !bounded||near<=far;
}


fn branch_padding(node: SceneObject, origin: vec3f, height: f32, display_gap: bool) -> f32 {
  let extent = max(abs(node.position_size.xyz - origin), abs(node.params.xyz - origin));
  return max(6.0 * length(extent) / (1.8 * height), select(0.0, 1.5, display_gap));
}

fn resolved_object(index: u32) -> SceneObject {
  var object = scene_objects[index];
  if(!geometry_card(object.identity.y)){object.params=vec4f(scene_objects[object.identity.w].params.xyz,object.params.w);}
  return object;
}

fn outline_eligible(sample: SceneSample, selected: bool, thickness: f32) -> bool {
  // Trait calls stay out of short-circuit operands: Tint turns those into branches.
  let bounded=geometry_bounded(sample.kind);
  return selected && bounded &&
    sample.base_hit==0u && !sample.query.hit && sample.status<2u && sample.query.gap < thickness;
}

// One total order for every pick: distance, then object id.
fn render_before(t:f32,id:u32,than_t:f32,than_id:u32)->bool {return t<than_t||(t==than_t&&id<than_id);}
// A tile holds only the working set between stages. Storage uses words, not WGSL bools.
struct DrawSample {
  p:vec3f,t:f32,n:vec3f,gap:f32,local:vec3f,gap_lower:f32,
  uv:vec2f,error:f32,local_error:f32,identity:vec4u,pending:f32,base_hit:u32,
};
fn draw_pack(s:SceneSample)->DrawSample {
  let flags=u32(s.query.hit)|(u32(s.pending.valid)<<1u);
  return DrawSample(s.query.p,s.query.t,s.query.n,s.query.gap,s.local,s.gap_lower,s.query.uv,
    s.error,s.local_error,vec4u(s.id,s.kind,s.status,flags),s.pending.lower,s.base_hit);
}
fn draw_unpack(s:DrawSample)->SceneSample {
  let q=Query((s.identity.w&1u)!=0u,s.t,s.gap,s.p,s.n,s.uv);
  return SceneSample(q,s.local,s.identity.x,s.identity.y,s.gap_lower,s.error,s.identity.z,
    Pending(s.pending,(s.identity.w&2u)!=0u),s.local_error,s.base_hit);
}
struct DrawPixel {
  hit:DrawSample,carrier:DrawSample,object:u32,flags:u32,halo_gap:f32,halo_uv:vec2f,outline_uv:vec2f,
  surface:MaterialSurface,
};
@group(1) @binding(0) var<storage,read_write> draw_work:array<DrawPixel>;
@group(1) @binding(1) var<uniform> draw_tile:vec4u;
const DRAW_HIT=1u;const DRAW_HALO=2u;const DRAW_OUTLINE=4u;const DRAW_UNKNOWN=8u;
const DRAW_LIGHT=vec3f(3.0,5.0,4.0);
fn draw_pixel(id:vec3u)->vec2u {return id.xy+vec2u(0u,draw_tile.x);}
fn draw_index(id:vec3u)->u32 {return id.y*frame_params.screen.x+id.x;}
fn draw_ray(pixel:vec2u)->vec3f {
  let width=f32(frame_params.screen.x);let height=f32(frame_params.screen.y);
  let sx=(2.0*(f32(pixel.x)+0.5)-width)/height;
  let sy=(height-2.0*(f32(pixel.y)+0.5))/height;
  return normalize(frame_params.forward.w*normalize(frame_params.forward.xyz)
    +sx*frame_params.right.xyz+sy*frame_params.up.xyz);
}
fn draw_delta(origin:vec3f,object:SceneObject)->vec3f {
  return scene_origin_delta(origin,vec3f(frame_params.origin.w,frame_params.right.w,frame_params.up.w),object);
}

// Bound each compiler's work to one stage; no inlining of traversal into shading or shadow rays.
@compute @workgroup_size(8,8)
fn trace(@builtin(global_invocation_id) id:vec3u) {
  let pixel=draw_pixel(id);if(any(pixel>=frame_params.screen.xy)){return;}
  let direction=draw_ray(pixel);let origin=frame_params.origin.xyz;
  let height=f32(frame_params.screen.y);let count=frame_params.screen.w;
  let mode=frame_params.screen.z&3u;let display_gap=mode==1u;let material_view=mode==3u;
  let pixel_span=2.0/(frame_params.forward.w*height);
  let relief=f32(frame_params.screen.z<4u);
  var nearest=empty_sample();var nearest_carrier=empty_sample();
  var pending=Pending(0.0,false);var nearest_hit=false;var nearest_index=0u;
  var behind_t=0.0;var behind_error=0.0;var behind_index=0u;var behind_id=0u;var behind_hit=false;
  var candidate_t=0.0;var candidate_index=0u;var candidate_id=0u;var candidate_found=false;var candidate_witness=false;
  var halo_uv=vec2f(0.0);var halo_gap=0.0;var halo_found=false;
  var outline_uv=vec2f(0.0);var outline_t=0.0;var outline_thickness=0.0;var outline_found=false;

  // The primary scan, one relief candidate and its fallback share one canonical query site.
  const scan_pass=0u;const relief_pass=1u;const fallback_pass=2u;
  var phase=scan_pass;var i=0u;
  loop {
    if(phase==scan_pass&&i>=count){
      nearest_carrier=nearest;
      if(!candidate_found||(nearest_hit&&render_before(nearest.query.t,nearest.id,candidate_t,candidate_id))){break;}
      phase=relief_pass;i=candidate_index;
    }
    let scanning=phase==scan_pass;
    if(scanning){
      let record=scene_objects[i];
      if(record.identity.x==0u){
        let padding=branch_padding(record,origin,height,display_gap);
        i=select(record.identity.y,i+1u,branch_intersects(record,origin,direction,padding));
        continue;
      }
    }
    let object=resolved_object(i);let delta=draw_delta(origin,object);
    let local_o=scene_local_vector(object,delta/object.position_size.w);
    let local_d=scene_local_vector(object,direction);
    let selected=scene_selected(object);
    if(scanning&&material_view){
      let limit=select(1e30,behind_t/max(0.01,1.0-6.0/(1.8*height))+behind_error,behind_hit&&height>4.0);
      let padding=select(0.0,6.0*(length(local_o)+2.0)/(1.8*height),selected);
      if(!scene_leaf_relevant(local_o,local_d,object,limit,padding)){i++;continue;}
    }
    let own=phase==relief_pass&&nearest_hit&&candidate_index==nearest_index;
    var carrier=nearest;
    if(!own){carrier=scene_canonical(local_o,local_d,object,phase==relief_pass&&candidate_witness);}
    if(!scanning){
      if(phase==fallback_pass){nearest=carrier;nearest_carrier=carrier;nearest_index=i;break;}
      let back_t=select(nearest.query.t,behind_t,own);
      let back_id=select(nearest.id,behind_id,own);let back_hit=select(nearest_hit,behind_hit,own);
      var sample=carrier;
      if(!candidate_witness){sample=material_texh_depth(carrier,direction,object,delta,pixel_span,relief);}
      if(sample.query.hit&&(!back_hit||!render_before(back_t,back_id,sample.query.t,sample.id))){
        nearest=sample;nearest_carrier=carrier;nearest_index=i;nearest_hit=true;
      }else if(own){
        nearest_hit=behind_hit;
        if(behind_hit){i=behind_index;phase=fallback_pass;continue;}
      }
      break;
    }

    pending=pending_min(pending,carrier.pending);
    if(carrier.query.hit&&(!nearest_hit||render_before(carrier.query.t,carrier.id,nearest.query.t,nearest.id))){
      behind_t=nearest.query.t;behind_error=nearest.error;behind_index=nearest_index;behind_id=nearest.id;behind_hit=nearest_hit;
      nearest=carrier;nearest_index=i;nearest_hit=true;
    }else if(carrier.query.hit&&(!behind_hit||render_before(carrier.query.t,carrier.id,behind_t,behind_id))){
      behind_t=carrier.query.t;behind_error=carrier.error;behind_index=i;behind_id=carrier.id;behind_hit=true;
    }
    if((material_view||material_field(object.params.w))&&(!candidate_found||render_before(carrier.query.t,carrier.id,candidate_t,candidate_id))&&scene_relief_candidate(carrier,local_o,local_d,object,relief)){
      candidate_t=carrier.query.t;candidate_index=i;candidate_id=carrier.id;candidate_found=true;
      candidate_witness=material_field(object.params.w)&&carrier.base_hit==0u;
    }
    let bounded=geometry_bounded(object.identity.y);
    if(display_gap&&bounded&&!carrier.query.hit&&carrier.status<2u&&(!halo_found||carrier.query.gap<halo_gap)){
      halo_gap=carrier.query.gap;halo_found=true;halo_uv=carrier.query.uv;
    }
    let t=carrier.query.t;let thickness=2.0*t*3.0/(1.8*height);
    if(outline_eligible(carrier,selected,thickness)&&(!outline_found||t<outline_t)){
      outline_uv=carrier.query.uv;outline_t=t;outline_thickness=thickness;outline_found=true;
    }
    i++;
  }
  let at=draw_index(id);
  let unknown=pending_before(pending,nearest_hit,nearest.query.t,nearest.error);
  let visible=nearest_hit&&!unknown;
  let outline=outline_found&&(!nearest_hit||outline_t<=nearest.query.t+outline_thickness);
  draw_work[at].flags=select(0u,DRAW_HIT,visible)|select(0u,DRAW_HALO,halo_found)
    |select(0u,DRAW_OUTLINE,outline)|select(0u,DRAW_UNKNOWN,unknown);
  if(visible){
    draw_work[at].hit=draw_pack(nearest);draw_work[at].carrier=draw_pack(nearest_carrier);
    draw_work[at].object=nearest_index;
  }
  if(halo_found){draw_work[at].halo_gap=halo_gap;draw_work[at].halo_uv=halo_uv;}
  if(outline){draw_work[at].outline_uv=outline_uv;}
}

@compute @workgroup_size(8,8)
fn shade(@builtin(global_invocation_id) id:vec3u) {
  let pixel=draw_pixel(id);if(any(pixel>=frame_params.screen.xy)){return;}
  let at=draw_index(id);if((draw_work[at].flags&DRAW_HIT)==0u){return;}
  let nearest=draw_unpack(draw_work[at].hit);let carrier=draw_unpack(draw_work[at].carrier);
  let object=resolved_object(draw_work[at].object);
  let material_view=(frame_params.screen.z&3u)==3u;
  var material:MaterialSurface;material.normal=nearest.query.n;
  if(material_view||material_field(object.params.w)){
    let span=2.0/(frame_params.forward.w*f32(frame_params.screen.y));
    material=texh_view_surface(nearest,carrier,draw_ray(pixel),object,draw_delta(frame_params.origin.xyz,object),span,material_view);
  }
  draw_work[at].surface=material;
}

@compute @workgroup_size(8,8)
fn draw(@builtin(global_invocation_id) id:vec3u) {
  let pixel=draw_pixel(id);if(any(pixel>=frame_params.screen.xy)){return;}
  let at=draw_index(id);let flags=draw_work[at].flags;
  var color=vec3f(0.96862745,0.9647059,0.9490196);var shadow_unknown=false;
  if((flags&DRAW_HIT)!=0u){
    var nearest=draw_unpack(draw_work[at].hit);let carrier=draw_unpack(draw_work[at].carrier);
    let object=resolved_object(draw_work[at].object);let size=object.position_size.w;
    let mode=frame_params.screen.z&3u;let material_view=mode==3u;let direction=draw_ray(pixel);
    let material=draw_work[at].surface;
    if(!material_view){nearest.query.n=material.normal;}
    let normal=select(surface_normal(nearest.query.n,carrier.query.n,direction,nearest.kind),material.normal,material_view);
    // Carrier shadows avoid treating a recessed brick face as inside its own occluder.
    let visibility=scene_shadow(carrier,object,normal,DRAW_LIGHT,frame_params.screen.w);
    let shadow=shadow_value(visibility);shadow_unknown=visibility.uncertain;
    if(material_view){color=material_shade(material,nearest.query.p,direction,DRAW_LIGHT,shadow);}
    else{
      var local_query=nearest.query;
      local_query.p=nearest.local*size;local_query.n=scene_local_vector(object,nearest.query.n);
      color=surface_shade(local_query,scene_local_vector(object,carrier.query.n),nearest.local,nearest.kind,
        scene_local_vector(object,direction),f32(frame_params.screen.y),size,
        mode,scene_local_vector(object,scene_origin_delta(DRAW_LIGHT,vec3f(0.0),object)),shadow);
    }
  }
  if((flags&DRAW_HALO)!=0u){
    let halo=clamp(1.0-draw_work[at].halo_gap/1.5,0.0,1.0);let uv=draw_work[at].halo_uv;
    color=mix(color,vec3f(uv,1.0-uv.x),halo*halo);
  }
  if((flags&DRAW_OUTLINE)!=0u){
    let uv=draw_work[at].outline_uv;
    let neon=mix(vec3f(1.0,0.12,0.25),vec3f(1.0,0.42,0.72),clamp(uv.x+uv.y,0.0,1.0));
    color=mix(color,neon,0.9);
  }
  if((flags&DRAW_UNKNOWN)!=0u||shadow_unknown){
    color=mix(vec3f(0.96,0.78,0.28),vec3f(0.99,0.93,0.73),f32((((pixel.x+pixel.y)/5u)&1u)!=0u));
  }
  textureStore(pixels,vec2i(pixel),vec4f(color,1.0));
}
