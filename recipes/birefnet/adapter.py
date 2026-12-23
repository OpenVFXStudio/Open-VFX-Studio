"""BiRefNet's network for OVS (Cut out person): a picture in, how much of each pixel is the subject out.

Written for OVS with PyTorch and torchvision alone, only what a picture needs in one go. The layers and their names follow the
makers' network so that its weights fit: https://github.com/ZhengPeng7/BiRefNet, MIT License, Copyright (c) 2024 ZhengPeng.
Its backbone is Swin Transformer (large, windows of 12): MIT License, Copyright (c) Microsoft Corporation.
"""

from __future__ import annotations

from pathlib import Path

import torch
import torch.nn.functional as F
from torch import nn
from torchvision.ops import deform_conv2d

WEIGHTS = "model.safetensors"
WINDOW = 12
#: Swin's four stages: how many blocks, and how many heads.
STAGES = ((2, 6), (2, 12), (18, 24), (2, 48))
WIDE = 192
#: Channels of the four sizes the decoder gets, the finest first: each size is seen in the picture and in one of half its size.
SIZES = tuple(2 * WIDE * 2**i for i in range(4))
#: In the file and not needed here: what only training used, and what is worked out below.
UNUSED = (".num_batches_tracked", ".relative_position_index")
TRAINING = ("decoder.conv_ms_spvn_", "decoder.gdt_convs_pred_")


def fitted(x, like):
    """`x` in the height and width of `like`."""
    size = like.shape[2:]
    return x if x.shape[2:] == size else F.interpolate(x, size=size, mode="bilinear", align_corners=True)


# ---- the backbone (Swin) ----
def windows(x):
    """b h w c → each window's pixels: (b * windows) (12 * 12) c."""
    b, h, w, c = x.shape
    x = x.view(b, h // WINDOW, WINDOW, w // WINDOW, WINDOW, c)
    return x.transpose(2, 3).reshape(-1, WINDOW * WINDOW, c)


def joined(x, b: int, h: int, w: int):
    """The other way round."""
    x = x.view(b, h // WINDOW, w // WINDOW, WINDOW, WINDOW, -1)
    return x.transpose(2, 3).reshape(b, h, w, -1)


def places():
    """For two pixels of a window, where the table has the weight of their distance."""
    at = torch.stack(torch.meshgrid(torch.arange(WINDOW), torch.arange(WINDOW), indexing="ij")).flatten(1)
    y, x = at[:, :, None] - at[:, None, :] + WINDOW - 1
    return (y * (2 * WINDOW - 1) + x).flatten()


class Attention(nn.Module):
    def __init__(self, wide: int, heads: int):
        super().__init__()
        self.heads = heads
        self.relative_position_bias_table = nn.Parameter(torch.zeros((2 * WINDOW - 1) ** 2, heads))
        self.qkv = nn.Linear(wide, 3 * wide)
        self.proj = nn.Linear(wide, wide)

    def forward(self, x, place, apart):
        n, m, c = x.shape
        q, k, v = self.qkv(x).view(n, m, 3, self.heads, c // self.heads).permute(2, 0, 3, 1, 4)
        bias = self.relative_position_bias_table[place].view(m, m, self.heads).permute(2, 0, 1)[None]
        if apart is not None:
            bias = (bias + apart[:, None]).repeat(n // len(apart), 1, 1, 1)
        x = F.scaled_dot_product_attention(q, k, v, attn_mask=bias)
        return self.proj(x.transpose(1, 2).reshape(n, m, c))


class Mlp(nn.Module):
    def __init__(self, wide: int):
        super().__init__()
        self.fc1 = nn.Linear(wide, 4 * wide)
        self.fc2 = nn.Linear(4 * wide, wide)

    def forward(self, x):
        return self.fc2(F.gelu(self.fc1(x)))


class Block(nn.Module):
    def __init__(self, wide: int, heads: int, moved: bool):
        super().__init__()
        self.by = WINDOW // 2 if moved else 0
        self.norm1 = nn.LayerNorm(wide)
        self.attn = Attention(wide, heads)
        self.norm2 = nn.LayerNorm(wide)
        self.mlp = Mlp(wide)

    def forward(self, x, place, apart):
        b, h, w, _ = x.shape
        y = F.pad(self.norm1(x), (0, 0, 0, -w % WINDOW, 0, -h % WINDOW))
        ph, pw = y.shape[1:3]
        if self.by:
            y = y.roll((-self.by, -self.by), (1, 2))
        y = joined(self.attn(windows(y), place, apart if self.by else None), b, ph, pw)
        if self.by:
            y = y.roll((self.by, self.by), (1, 2))
        x = x + y[:, :h, :w]
        return x + self.mlp(self.norm2(x))


class Halved(nn.Module):
    """Four pixels made one, with twice the channels."""

    def __init__(self, wide: int):
        super().__init__()
        self.reduction = nn.Linear(4 * wide, 2 * wide, bias=False)
        self.norm = nn.LayerNorm(4 * wide)

    def forward(self, x):
        x = F.pad(x, (0, 0, 0, x.shape[2] % 2, 0, x.shape[1] % 2))
        x = torch.cat((x[:, 0::2, 0::2], x[:, 1::2, 0::2], x[:, 0::2, 1::2], x[:, 1::2, 1::2]), -1)
        return self.reduction(self.norm(x))


class Stage(nn.Module):
    def __init__(self, wide: int, blocks: int, heads: int, last: bool):
        super().__init__()
        self.blocks = nn.ModuleList(Block(wide, heads, moved=i % 2 == 1) for i in range(blocks))
        self.downsample = None if last else Halved(wide)

    def forward(self, x, place):
        # Of a window that was moved over the picture's edge, only what truly lies side by side sees each other.
        h, w = (n + -n % WINDOW for n in x.shape[1:3])
        part = torch.zeros(1, h, w, 1, device=x.device)
        cuts = (slice(0, -WINDOW), slice(-WINDOW, -(WINDOW // 2)), slice(-(WINDOW // 2), None))
        for i, a in enumerate(cuts):
            for j, b in enumerate(cuts):
                part[:, a, b] = 3 * i + j
        part = windows(part)[..., 0]
        apart = (part[:, None] != part[:, :, None]).to(x.dtype) * -100.0
        for block in self.blocks:
            x = block(x, place, apart)
        return x


class Patches(nn.Module):
    def __init__(self):
        super().__init__()
        self.proj = nn.Conv2d(3, WIDE, 4, 4)
        self.norm = nn.LayerNorm(WIDE)

    def forward(self, x):
        x = F.pad(x, (0, -x.shape[3] % 4, 0, -x.shape[2] % 4))
        return self.norm(self.proj(x).permute(0, 2, 3, 1))


class Swin(nn.Module):
    def __init__(self):
        super().__init__()
        self.patch_embed = Patches()
        self.layers = nn.ModuleList(Stage(WIDE * 2**i, n, heads, i == 3) for i, (n, heads) in enumerate(STAGES))
        for i in range(4):
            self.add_module(f"norm{i}", nn.LayerNorm(WIDE * 2**i))
        self.register_buffer("place", places(), persistent=False)

    def forward(self, x):
        x, out = self.patch_embed(x), []
        for i, stage in enumerate(self.layers):
            x = stage(x, self.place)
            out.append(getattr(self, f"norm{i}")(x).permute(0, 3, 1, 2))
            if stage.downsample is not None:
                x = stage.downsample(x)
        return out


# ---- the decoder ----
class Deformed(nn.Module):
    """A convolution that chooses for each pixel where it looks."""

    def __init__(self, a: int, b: int, size: int):
        super().__init__()
        self.pad = size // 2
        self.offset_conv = nn.Conv2d(a, 2 * size * size, size, padding=self.pad)
        self.modulator_conv = nn.Conv2d(a, size * size, size, padding=self.pad)
        self.regular_conv = nn.Conv2d(a, b, size, padding=self.pad, bias=False)

    def forward(self, x):
        how_much = 2 * torch.sigmoid(self.modulator_conv(x))
        return deform_conv2d(x, self.offset_conv(x), self.regular_conv.weight, padding=self.pad, mask=how_much)


class Look(nn.Module):
    def __init__(self, a: int, b: int, size: int):
        super().__init__()
        self.atrous_conv = Deformed(a, b, size)
        self.bn = nn.BatchNorm2d(b)

    def forward(self, x):
        return F.relu(self.bn(self.atrous_conv(x)))


class Around(nn.Module):
    """Each pixel with what is near it, farther from it, and the whole picture."""

    def __init__(self, wide=64, each=256):
        super().__init__()
        self.aspp1 = Look(wide, each, 1)
        self.aspp_deforms = nn.ModuleList(Look(wide, each, size) for size in (1, 3, 7))
        self.global_avg_pool = nn.Sequential(nn.AdaptiveAvgPool2d(1), nn.Conv2d(wide, each, 1, bias=False), nn.BatchNorm2d(each), nn.ReLU())
        self.conv1 = nn.Conv2d(5 * each, wide, 1, bias=False)
        self.bn1 = nn.BatchNorm2d(wide)

    def forward(self, x):
        whole = self.global_avg_pool(x).expand(-1, -1, *x.shape[2:])
        x = torch.cat((self.aspp1(x), *(look(x) for look in self.aspp_deforms), whole), 1)
        return F.relu(self.bn1(self.conv1(x)))


class Decode(nn.Module):
    def __init__(self, a: int, b: int):
        super().__init__()
        self.conv_in = nn.Conv2d(a, 64, 3, padding=1)
        self.bn_in = nn.BatchNorm2d(64)
        self.dec_att = Around()
        self.conv_out = nn.Conv2d(64, b, 3, padding=1)
        self.bn_out = nn.BatchNorm2d(b)

    def forward(self, x):
        return self.bn_out(self.conv_out(self.dec_att(F.relu(self.bn_in(self.conv_in(x))))))


class Tiles(nn.Module):
    """The picture itself, cut into tiles of the size at hand and laid over each other as channels."""

    def __init__(self, a: int, b: int):
        super().__init__()
        self.conv1 = nn.Conv2d(a, 64, 3, padding=1)
        self.conv_out = nn.Conv2d(64, b, 3, padding=1)

    def forward(self, picture, like):
        b, c, h, w = picture.shape
        rows, cols = h // like.shape[2], w // like.shape[3]
        x = picture.view(b, c, rows, h // rows, cols, w // cols).transpose(3, 4)
        return self.conv_out(self.conv1(fitted(x.reshape(b, c * rows * cols, h // rows, w // cols), like)))


class Side(nn.Module):
    def __init__(self, wide: int):
        super().__init__()
        self.conv = nn.Conv2d(wide, wide, 1)

    def forward(self, x):
        return self.conv(x)


class Decoder(nn.Module):
    def __init__(self):
        super().__init__()
        c1, c2, c3, c4 = SIZES
        for i, (tiles, wide) in enumerate(((1, c1), (4, c2), (8, c3), (16, c4), (32, c4)), 1):
            self.add_module(f"ipt_blk{i}", Tiles(3 * tiles * tiles, wide // 8))
        for i, (a, more, b) in enumerate(((c1, c2, c1 // 2), (c2, c3, c1), (c3, c4, c2), (c4, c4, c3)), 1):
            self.add_module(f"decoder_block{i}", Decode(a + more // 8, b))
        self.conv_out1 = nn.Sequential(nn.Conv2d(c1 // 2 + c1 // 8, 1, 1))
        for i, wide in ((2, c1), (3, c2), (4, c3)):
            self.add_module(f"lateral_block{i}", Side(wide))
            self.add_module(f"gdt_convs_{i}", nn.Sequential(nn.Conv2d(wide, 16, 3, padding=1), nn.BatchNorm2d(16), nn.ReLU()))
            self.add_module(f"gdt_convs_attn_{i}", nn.Sequential(nn.Conv2d(16, 1, 1)))

    def forward(self, picture, sizes):
        layer, x = self.get_submodule, sizes[3]
        x = torch.cat((x, self.ipt_blk5(picture, x)), 1)
        for i in (4, 3, 2):
            x = layer(f"decoder_block{i}")(x)
            x = x * layer(f"gdt_convs_attn_{i}")(layer(f"gdt_convs_{i}")(x)).sigmoid()
            finer = sizes[i - 2]
            x = fitted(x, finer) + layer(f"lateral_block{i}")(finer)
            x = torch.cat((x, layer(f"ipt_blk{i}")(picture, x)), 1)
        x = fitted(self.decoder_block1(x), picture)
        return self.conv_out1(torch.cat((x, self.ipt_blk1(picture, x)), 1))


class BiRefNet(nn.Module):
    def __init__(self):
        super().__init__()
        self.bb = Swin()
        self.squeeze_module = nn.Sequential(Decode(sum(SIZES), SIZES[3]))
        self.decoder = Decoder()

    def forward(self, x):
        half = F.interpolate(x, size=(x.shape[2] // 2, x.shape[3] // 2), mode="bilinear", align_corners=True)
        sizes = [torch.cat((a, fitted(b, a)), 1) for a, b in zip(self.bb(x), self.bb(half))]
        sizes[3] = self.squeeze_module(torch.cat([fitted(s, sizes[3]) for s in sizes], 1))
        return self.decoder(x, sizes)


def network(folder: str | Path) -> nn.Module:
    """The network with its weights, on the processor, in the precision of the file."""
    from safetensors.torch import load_file

    weights = load_file(str(Path(folder) / WEIGHTS))
    weights = {k: v for k, v in weights.items() if not k.endswith(UNUSED) and not k.startswith(TRAINING)}
    with torch.device("meta"):
        net = BiRefNet()
    fit = net.load_state_dict(weights, strict=False, assign=True)
    lost = [k for k in fit.missing_keys if not k.endswith(UNUSED)]
    if lost or fit.unexpected_keys:
        raise RuntimeError(f"The weights do not fit the network: missing {lost[:4]}, too many {fit.unexpected_keys[:4]}")
    for m in net.modules():
        if isinstance(m, nn.BatchNorm2d):
            m.num_batches_tracked = None
    net.bb.place = places()
    return net.requires_grad_(False).train(False)
