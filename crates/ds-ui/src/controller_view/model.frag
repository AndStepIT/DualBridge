#version 330 core
in vec3 local;
in vec3 viewNormal;
in vec4 viewTangent;
in vec2 texcoord;
in float visibility;
flat in ivec4 part; // input id, material, texture group, clear cap
flat in vec4 highlight;
uniform sampler2DArray maps;
uniform vec3 shell;
uniform vec3 lightbar;
uniform int leds;
uniform vec2 haptics;
uniform mat4 joints[22];
uniform vec4 highlights[22];
out vec4 color;

// Reflections of the two elongated studio lights in the cap bevels.
float softbox(vec3 r, vec3 axis, vec2 size, float blur) {
    vec3 u = normalize(cross(axis,vec3(0.,1.,0.)));
    vec3 v = cross(u,axis);
    vec2 d = abs(vec2(dot(r,u),dot(r,v))) - size*dot(r,axis);
    return 1. - smoothstep(-blur,blur,max(d.x,d.y));
}

void main() {
    int matId = part.y;
    bool cover = part.w == 1;
    bool stick = part.x == 13 || part.x == 14;
    bool insertKey = part.x >= 1 && part.x <= 8;
    bool housing = matId == 3 || matId == 4 || matId == 7 || part.z == 2;
    vec4 albedo = texture(maps,vec3(texcoord,min(part.z,1)));
    vec4 detail = texture(maps,vec3(texcoord,part.z+2));
    vec3 N = normalize(viewNormal);
    vec3 T = normalize(viewTangent.xyz - N * dot(N,viewTangent.xyz));
    vec3 B = cross(N,T) * viewTangent.w;
    vec2 xy = (detail.xy*2.-1.) * (stick ? .90 : .66);
    vec3 n = normalize(mat3(T,B,N) * vec3(xy,sqrt(max(.01,1.-dot(xy,xy)))));
    vec3 V = vec3(0.,0.,1.);
    if (cover && N.z < 0.) discard;
    float facing = max(0.,n.z);
    vec3 reflection = reflect(-V,n);
    float fresnel = pow(1.-facing,4.);
    float ao = clamp(visibility,0.,1.);
    float grain = detail.a - .5;
    float rough = clamp(detail.b + grain * .10,.22,.93);
    float edgeLight = softbox(reflection,normalize(vec3(.84,-.32,.37)),vec2(.13,.75),rough*.54);
    float keyLight = softbox(reflection,normalize(vec3(-.32,-.83,.56)),vec2(.72,.19),rough*.66);
    float reflectionLevel = edgeLight*.65 + keyLight;
    if(cover) {
        float a = clamp(.065 + .44*reflectionLevel + fresnel*.61,.065,.82);
        vec3 glass = mix(vec3(.42,.46,.54),vec3(.99,1.,1.),min(1.,reflectionLevel + facing*.25));
        if (part.x <= 4) {
            // Reflect a narrow softbox on the clear lip, leaving the
            // underlying printed insert visible through the centre.
            vec2 q=local.xy-vec2(268.,206.2);
            vec2 offset=abs(q.x)>abs(q.y) ? vec2(sign(q.x),0.) : vec2(0.,sign(q.y));
            vec2 lens=(q-offset*63.3)/27.;
            float r=length(lens);
            float glint=pow(max(0.,dot(lens,vec2(-.52,-.83))),3.);
            float ring=smoothstep(.70,.97,r);
            a=clamp(a+.38*ring+.45*glint,.06,.94);
            glass=mix(glass,vec3(.44,.49,.59),ring*.76);
            glass+=glint*1.25 + .50*reflectionLevel;
        } else {
            // Catch the studio light along the bevels of the D-pad.
            float bevel = smoothstep(.10,.56,length(N.xy));
            a = min(.86,a+.28*bevel);
            glass += bevel*max(0.,dot(N,vec3(-.5,-.83,.04)))*.85;
        }
        color=vec4(glass,a);
        return;
    }

    vec3 base = albedo.rgb * vec3(1.,1.02,1.035);
    vec2 p = vec2(abs(local.x),local.y);
    if(housing) {
        float printMask = part.z==2 ? 1. : clamp(albedo.r/.90,0.,1.);
        base = shell * printMask;
    } else if (insertKey || matId==17 || matId==18) {
        float ink = smoothstep(.57,.90,albedo.r);
        vec3 cap = mix(shell,vec3(.85,.87,.94),.27);
        vec3 mark = shell.g<.70 ? vec3(.92,.92,.99) : vec3(.46,.48,.54);
        base = mix(mark,cap,ink);
    } else if(stick) {
        base = vec3(.215,.225,.245) * (.90+.4*albedo.r);
    } else if(matId==15) {
        base = vec3(.23,.235,.275);
    } else if(matId==5 || matId==6) {
        base *= vec3(.72,.75,.66);
    }

    // Broad neutral key and cool fill. The occlusion term is traced
    // offline, so rotating the gamepad doesn't require shadow passes.
    float key = max(0.,dot(n,normalize(vec3(-.44,-.69,.84))));
    float fill = max(0.,dot(n,normalize(vec3(.87,-.08,.54))));
    float rim = pow(max(0.,dot(n,normalize(vec3(.75,-.38,-.16)))),3.);
    vec3 irradiance = vec3(.40,.41,.445) + key*vec3(.51,.50,.49)
        + fill*vec3(.145,.147,.165) + .108*facing;
    float specular = stick ? .067 : mix(.154,.045,rough);
    if (housing) specular *= .68;
    float spec = pow(max(dot(reflection,normalize(vec3(-.40,-.64,.72))),0.),mix(24.,3.,rough));
    vec3 rgb = base*irradiance*(.34+.66*ao);
    if(matId==3 || matId==4) {
        vec2 delta = abs(p-vec2(268.,210.));
        float distanceToKey=length(vec2(max(delta.x,delta.y)-63.3,min(delta.x,delta.y)));
        float contact=1.-smoothstep(25.,40.,distanceToKey);
        if(local.x<0.) contact=(1.-smoothstep(44.,87.,length(delta)))*.40;
        rgb *= 1.-.265*contact*smoothstep(52.,82.,local.z);
        rgb *= 1.-.17*(1.-smoothstep(13.,31.,length(p-vec2(201.,117.))));
    }
    if(insertKey) rgb *= .95+.065*facing;
    if(part.x>=5 && part.x<=8) {
        rgb += .125*(1.-ao)*smoothstep(80.,90.,local.z);
    }
    rgb += specular * (reflectionLevel*.87 + spec*.64) * (.21+.79*ao);
    rgb += vec3(.78,.74,1.) * (rim*.115+fresnel*.12) * ao;

    if(matId==8) {
        // The lower edge houses the five player LEDs.
        float side = smoothstep(107.,138.,p.x);
        float index = clamp(round(local.x/13.)+2.,0.,4.);
        vec2 led = abs(vec2(local.x-(index-2.)*13.,local.y-241.5));
        float dotMask = 1.-smoothstep(0.,1.2,max(led.x-3.1,led.y-1.6));
        vec3 ledColor = ((leds >> int(index)) & 1)==1 ? vec3(.99,.995,1.) : vec3(.23,.24,.28);
        rgb = mix(vec3(.083,.085,.12),lightbar*.89+max(lightbar.r,max(lightbar.g,lightbar.b))*.13,side);
        rgb = mix(rgb,ledColor,dotMask);
    }
    if(part.z==0 && matId!=8 && local.z>30.) {
        float dist = abs(p.x-(138.+(235.-local.y)*.234));
        rgb += lightbar * (.19 * exp(-dist*.10) * (1.-smoothstep(205.,250.,p.y))) * smoothstep(30.,65.,local.z);
    }
    if(housing) {
        float level = local.x<0. ? haptics.x : haptics.y;
        rgb = mix(rgb,vec3(.69,.46,1.),smoothstep(370.,560.,p.y)*level*.78);
    }
    // Preserve the printed legend and material response when pressed.
    float intensity = highlight.a;
    vec3 tint = highlight.rgb;
    if (insertKey) tint = mix(vec3(1.),tint,smoothstep(.62,.85,albedo.r));
    if (stick) intensity *= mix(.08,.80,smoothstep(96.,118.,local.z));
    rgb = mix(rgb,tint*(.48+.53*facing)+spec*.12,intensity);
    if(matId==7) {
        for(int i=20;i<22;i++) {
            float d=distance(local.xy,joints[i][3].xy);
            float aa=max(fwidth(d),.6);
            float disc=1.-smoothstep(9.-aa,9.+aa,d);
            float ring=1.-smoothstep(1.-aa,1.+aa,abs(d-13.));
            if(joints[i][3].z > 0.) rgb=mix(rgb,highlights[i].rgb,max(disc,ring));
        }
    }
    rgb += (stick ? .053 : housing ? .047 : .015)*grain;
    color=vec4(rgb,1.);
}
