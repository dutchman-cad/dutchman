# Alibre Design assembly fixtures (CC0-1.0)

`asm_two.AD_ASM`, `asm_repeat.AD_ASM`, `asm_box.AD_PRT`, and `asm_cylinder.AD_PRT` are
copied unchanged from cadmpeg's public corpus, `corpus/alibre` at https://github.com/cadmpeg/cadmpeg
(CC0-1.0, authored by the cadmpeg project contributors with Alibre Design Expert 28.1.1,
acquired 2026-11-24).

- `asm_box.AD_PRT`: a 20 x 30 x 10 mm box, six planar faces.
- `asm_cylinder.AD_PRT`: a cylinder of radius 10 mm and height 15 mm.
- `asm_two.AD_ASM`: `asm_box<1>` at (0, 0, 0) mm, anchored, and `asm_cylinder<1>` at
  (40, 0, 0) mm; identity rotations. Its two components are the part files beside it.
- `asm_repeat.AD_ASM`: the box at (0, 0, 0) and (0, 40, 10) mm and the cylinder at
  (-40, 0, 0) and (0, -40, 0) mm, from the same two part files.

SHA-256:

```
30c1986989047bfb06a16990a47ebcc6add85ae072d668e9955567e65c7be860  asm_two.AD_ASM
c4fee18548575072bd060addde07f1647145d54ccf46e7eb4fba30d98b76dbcc  asm_box.AD_PRT
02d37143c4f702dc0abc11a2bfd0c9cae0efbaf91797a2063043c98e4915411f  asm_cylinder.AD_PRT
8be82feb4cb270363c83a6234fe25f048cb12916fe92cd1876a8f0587b159c28  asm_repeat.AD_ASM
```
