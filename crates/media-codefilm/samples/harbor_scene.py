import bpy, math, os, random, sys
out=sys.argv[sys.argv.index("--")+1]
bpy.ops.wm.read_factory_settings(use_empty=True)
sc=bpy.context.scene; sc.render.engine='CYCLES'
dev=os.environ.get("STUDIO_DEVICE","CPU")
if dev!="CPU":
    pr=bpy.context.preferences.addons['cycles'].preferences; pr.compute_device_type=dev; pr.get_devices()
    for d in pr.devices: d.use=(d.type==dev)
    sc.cycles.device='GPU'
sc.cycles.samples=160; sc.cycles.use_denoising=True
sc.render.resolution_x=2720; sc.render.resolution_y=2040; sc.render.image_settings.file_format='PNG'
sc.view_settings.view_transform='AgX'; sc.view_settings.look='AgX - Medium High Contrast'; sc.view_settings.exposure=.35
def mat(n,c,r=.6,**k):
    m=bpy.data.materials.new(n); m.use_nodes=True; b=m.node_tree.nodes['Principled BSDF']; b.inputs['Base Color'].default_value=(*c,1); b.inputs['Roughness'].default_value=r
    for a,v in k.items(): b.inputs[a].default_value=v
    return m
w=bpy.data.worlds.new("w"); sc.world=w; w.use_nodes=True; nt=w.node_tree; sky=nt.nodes.new('ShaderNodeTexSky')
print("SKY", [i.identifier for i in sky.bl_rna.properties['sky_type'].enum_items])
for t in ('MULTIPLE_SCATTERING','NISHITA'):
    try: sky.sky_type=t; break
    except Exception: pass
for a,v in dict(sun_elevation=math.radians(4),sun_rotation=math.radians(24),sun_intensity=.35,sun_size=math.radians(1.2)).items():
    try: setattr(sky,a,v)
    except Exception as e: print(a,e)
nt.links.new(sky.outputs[0],nt.nodes['Background'].inputs[0]); nt.nodes['Background'].inputs[1].default_value=.32
bpy.ops.mesh.primitive_plane_add(); sea=bpy.context.object; o=sea.modifiers.new("o","OCEAN")
o.geometry_mode='GENERATE'; o.repeat_x=o.repeat_y=9; o.resolution=o.viewport_resolution=17; o.spatial_size=46; o.wave_scale=.42; o.choppiness=.9; o.wind_velocity=6; o.wave_alignment=.35; o.time=2
o.random_seed=4
sea.location=(-190,-12,0)
sm=mat("sea",(.012,.035,.036),.07,**{'IOR':1.33}); sea.data.materials.append(sm)
for p in sea.data.polygons: p.use_smooth=True
from mathutils import noise, Vector
def hills(y,h,seed,c,x0=-420,x1=420,n=260,depth=60):
    vs,fs=[],[]
    for i in range(n+1):
        x=x0+(x1-x0)*i/n
        t=h*(.35+.9*max(0,noise.fractal(Vector((x*.007+seed,seed,0)),1,2,5)+.35))*min(1,abs(x-60)/110+.12)
        vs+= [(x,y,-1),(x,y+depth*.4,t*.72),(x,y+depth,t)]
        if i<n:
            a=i*3; fs+=[(a,a+3,a+4,a+1),(a+1,a+4,a+5,a+2)]
    m=bpy.data.meshes.new("h"); m.from_pydata(vs,[],fs); ob=bpy.data.objects.new("h",m); sc.collection.objects.link(ob); m.materials.append(c)
    for p in m.polygons: p.use_smooth=True
hills(330,42,3,mat("h1",(.05,.075,.075),1)); hills(620,88,8,mat("h2",(.12,.16,.17),1),-700,700)
# breakwater of rough stones, and a small light at its end
rk=mat("rock",(.075,.07,.062),.9); random.seed(5)
for i in range(260):
    f=random.random(); x=-70+f*82; r=random.uniform(.7,1.7)
    bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=2,radius=r,location=(x,96+random.uniform(-2.6,2.6)-f*8,random.uniform(-.4,1.5)-abs(random.gauss(0,.4)))); b=bpy.context.object
    b.scale=(random.uniform(.8,1.3),random.uniform(.8,1.3),random.uniform(.6,.9)); b.rotation_euler=(random.random()*3,random.random()*3,random.random()*3)
    for v in b.data.vertices: v.co*=1+.22*noise.noise(v.co*1.1+Vector((i,0,0)))
    b.data.materials.append(rk)
wh=mat("white",(.78,.76,.7),.6); red=mat("red",(.55,.05,.02),.5)
bpy.ops.mesh.primitive_cone_add(vertices=40,radius1=1.7,radius2=1.15,depth=9,location=(11,88,6)); bpy.context.object.data.materials.append(wh)
bpy.ops.mesh.primitive_cylinder_add(vertices=40,radius=1.6,depth=.35,location=(11,88,10.6)); bpy.context.object.data.materials.append(red)
bpy.ops.mesh.primitive_cylinder_add(vertices=24,radius=.85,depth=1.5,location=(11,88,11.5)); lm=mat("lamp",(1,.8,.5),.3); bs=lm.node_tree.nodes['Principled BSDF']; bs.inputs['Emission Color'].default_value=(1,.62,.25,1); bs.inputs['Emission Strength'].default_value=6; bpy.context.object.data.materials.append(lm)
bpy.ops.mesh.primitive_cone_add(vertices=30,radius1=1.25,radius2=.1,depth=.9,location=(11,88,12.7)); bpy.context.object.data.materials.append(red)
# dune grass near the lens
gm=mat("grass",(.13,.12,.045),.8); gm.node_tree.nodes['Principled BSDF'].inputs['Transmission Weight'].default_value=.0
vs,fs=[],[]
for i in range(1500):
    x=random.gauss(-1.3 if random.random()<.62 else 1.6,.62); y=random.uniform(2.6,4.4); h=random.uniform(.35,.95)*(1.05 if x<0 else .8); lean=random.gauss(.22,.2); wd=random.uniform(.004,.009); base=len(vs)
    for k in range(9):
        t=k/8; px=x+lean*h*t**2; pz=.62+h*t*(1-.22*abs(lean)*t); vs+=[(px-wd*(1-t**2),y+.1*t*t,pz),(px+wd*(1-t**2),y+.1*t*t,pz)]
        if k<8: a=base+k*2; fs.append((a,a+1,a+3,a+2))
m=bpy.data.meshes.new("g"); m.from_pydata(vs,[],fs); grass=bpy.data.objects.new("g",m); sc.collection.objects.link(grass); m.materials.append(gm)
cam=bpy.data.cameras.new("c"); co=bpy.data.objects.new("c",cam); sc.collection.objects.link(co); sc.camera=co; cam.lens=34; co.location=(0,0,2.15); co.rotation_euler=(math.radians(91.2),0,math.radians(-3)); cam.clip_end=3000
cam.dof.use_dof=True; cam.dof.focus_distance=60; cam.dof.aperture_fstop=5.6
grass.hide_render=True; sc.render.filepath=out+"/harbor.png"; bpy.ops.render.render(write_still=True)
for ob in sc.objects:
    if ob.type=='MESH': ob.hide_render=True
grass.hide_render=False; sc.render.film_transparent=True; sc.cycles.samples=96; sc.render.filepath=out+"/harbor-front.png"; bpy.ops.render.render(write_still=True)
