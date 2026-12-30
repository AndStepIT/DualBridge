#version 330 core
layout(location=0) in vec4 positionAO;
layout(location=1) in vec3 normal;
layout(location=2) in vec4 tangent;
layout(location=3) in vec2 uv;
layout(location=4) in vec4 ids;
uniform mat4 joints[22];
uniform vec4 highlights[22];
uniform mat4 camera;
uniform vec2 scale;
out vec3 local;
out vec3 viewNormal;
out vec4 viewTangent;
out vec2 texcoord;
out float visibility;
flat out ivec4 part;
flat out vec4 highlight;

void main() {
    part = ivec4(ids);
    mat4 joint = joints[part.x];
    // Map the glTF coordinate system onto the axes used by input reports.
    vec3 flip = vec3(1., -1., 1.);
    local = positionAO.xyz * flip * 430. + vec3(0.,325.,-42.);
    mat3 rotation = mat3(camera) * mat3(joint);
    vec3 p = (camera * joint * vec4(local,1.)).xyz;
    viewNormal = rotation * (flip * normal);
    viewTangent = vec4(rotation * (flip * tangent.xyz), -tangent.w);
    highlight = highlights[part.x];
    texcoord = uv;
    visibility = positionAO.w;
    gl_Position = vec4(p.xy * scale, -p.z / 720., 1.);
}
