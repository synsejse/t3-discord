# Libraries egui/winit dlopen() at runtime (they are not linked, so Nix must
# put them on LD_LIBRARY_PATH explicitly).
pkgs: with pkgs; [
  wayland
  libxkbcommon
  libGL
  vulkan-loader
  libx11
  libxcursor
  libxi
  libxrandr
]
