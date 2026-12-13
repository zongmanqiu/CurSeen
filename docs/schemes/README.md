# 键盘桌宠方案快照：cat-keyboard（2026-12-01）

这是 `assets/KeyboardPet/cat-keyboard/` 的**只读快照**，用于在推进 DDNet 部件方案时保住当前可用方案。
它**不会**出现在面板的「形象」下拉里（枚举只扫 `assets/KeyboardPet/` 下的目录）。

## 恢复方式

```bash
cp -r main/docs/schemes/cat-keyboard-2026-12-01 main/assets/KeyboardPet/cat-keyboard
```

## 它由什么组成（33 张 PNG + 1 份 skin.json）

| 角色 | 文件 | 张数 | 尺寸 | 说明 |
|---|---|---|---|---|
| 底图 | `base.png` | 1 | 612×354 RGBA | 白猫 + 键盘 + 鼠标垫 + **补出的另一只手** |
| 键帽高亮 | `keys/*.png` | 15 | 612×354 | `1..7 / q w e r t a s d / space`，青色 (75,248,255) |
| 手部姿态 | `paw/*.png` | 16 | 612×354 | `leftup`（闲置）+ 15 个键位按下姿态，**单选** |
| 鼠标 | `mouse.png` | 1 | 104×68 | 在 `mouse_pad=[0,187,269,130]` 里跟随真实光标 |
| 元数据 | `skin.json` | — | — | `base / key_dirs / paw_dirs / paw_idle / mouse / mouse_pad` |
| 原图备档 | `cat_original.png` | 1 | 612×354 | 补手前的原始底图 |

素材来源：**bongocat-plus**（MIT，`cats/keyboard/`）。补手是本地合成（镜像 + 按桌沿 10.04° 旋转），
脚本见 `temp/bake_second_hand.py`。
