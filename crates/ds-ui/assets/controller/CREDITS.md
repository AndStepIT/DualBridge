# Playstation 5 Dualsense

Model and texture maps by [AHarmlessPotato](https://sketchfab.com/AHarmlessPotato).
[Original on Sketchfab](https://sketchfab.com/3d-models/playstation-5-dualsense-878c1f882808477ab81c2fe86d5a3936)
licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

The source for this conversion is the [part-separated GLB prepared by maabra](https://github.com/maabra/dualsense-customizer/blob/0133029c16d05507c6b8cf3034a23d9e2a3cbe8c/public/models/dualsense-low.glb).
The model and its derivatives in this directory retain CC BY 4.0.
DualSense Bridge maps the parts to live inputs, quantizes and compresses the mesh,
bakes ambient occlusion, separates translucent caps, reshapes the moving
stick bases and their stationary sockets, and supplies its own
lighting, material response, colors, touch and LED effects.
Included texture PNGs are extracted unchanged from the GLB.

To rebuild from the linked GLB with Python 3.12, NumPy and embreex 4.4.0.post1,
run `python crates/ds-ui/tools/pack_model.py path/to/dualsense-low.glb`.
The application builds offline with the prepared assets.
