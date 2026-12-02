#!/bin/bash
R=$(ls -d ~/.cargo/registry/src/*/ | head -1)
sed -n '120,135p;480,500p;515,660p' $R/gpui-pre-wgpu-0.3.15/src/wgpu_context.rs
grep -rn 'compositor_gpu\|CompositorGpuHint\|dmabuf\|main_device' $R/gpui-pre-linux-0.3.15/src | head -20