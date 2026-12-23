"""LaMa's network (big) for OVS (Remove object): a picture and what is to go in, the whole picture with that part painted out.

Written for OVS with PyTorch alone. The layers and their names follow the makers' network so that its weights fit:
https://github.com/advimman/lama, Apache License 2.0, Copyright 2021 Samsung Research.
The weights lie in a TorchScript file, which is a program too. It is never run or loaded as one: only the numbers are read out of it.
"""

from __future__ import annotations

from pathlib import Path

import torch
import torch.nn.functional as F
from torch import nn

from ovs_engine.util import torchscript_weights

WEIGHTS = "lama.pt"
#: In the file, before the name of each weight.
BEFORE = "_wrapped.generator."
#: Channels that see what is near, and those that see the whole picture.
NEAR, WHOLE = 128, 384


class Near(nn.Module):
    """A convolution that sees the picture mirrored beyond its edges."""

    def __init__(self, a: int, b: int, size: int = 3, step: int = 1):
        super().__init__()
        self.weight = nn.Parameter(torch.zeros(b, a, size, size))
        self.pad, self.step = size // 2, step

    def forward(self, x):
        return F.conv2d(F.pad(x, (self.pad,) * 4, mode="reflect"), self.weight, stride=self.step)


class Waves(nn.Module):
    """Works on the picture's waves: each number of them belongs to the whole picture."""

    def __init__(self, wide: int):
        super().__init__()
        self.conv_layer = nn.Conv2d(2 * wide, 2 * wide, 1, bias=False)
        self.bn = nn.BatchNorm2d(2 * wide)

    def forward(self, x):
        size = x.shape[2:]
        x = torch.view_as_real(torch.fft.rfftn(x, dim=(-2, -1), norm="ortho")).permute(0, 1, 4, 2, 3).flatten(1, 2)
        x = F.relu(self.bn(self.conv_layer(x)), inplace=True)
        x = x.unflatten(1, (-1, 2)).permute(0, 1, 3, 4, 2).contiguous()
        return torch.fft.irfftn(torch.view_as_complex(x), s=size, dim=(-2, -1), norm="ortho")


class Spectral(nn.Module):
    def __init__(self, wide: int):
        super().__init__()
        self.conv1 = nn.Sequential(nn.Conv2d(wide, wide // 2, 1, bias=False), nn.BatchNorm2d(wide // 2), nn.ReLU(inplace=True))
        self.fu = Waves(wide // 2)
        self.conv2 = nn.Conv2d(wide // 2, wide, 1, bias=False)

    def forward(self, x):
        x = self.conv1(x)
        return self.conv2(x + self.fu(x))


class Mixed(nn.Module):
    """One layer of both kinds of channels, each hearing of the other."""

    def __init__(self, near: tuple[int, int], whole: tuple[int, int], size: int = 3, step: int = 1):
        super().__init__()
        self.ffc = nn.Module()
        self.ffc.convl2l = Near(near[0], near[1], size, step)
        self.bn_l = nn.BatchNorm2d(near[1])
        if whole[1]:
            self.ffc.convl2g = Near(near[0], whole[1], size, step)
            self.bn_g = nn.BatchNorm2d(whole[1])
        if whole[0]:
            self.ffc.convg2l = Near(whole[0], near[1], size, step)
            self.ffc.convg2g = Spectral(whole[0])

    def forward(self, both):
        x, y = both
        conv = self.ffc
        near = conv.convl2l(x)
        if y is not None:
            near += conv.convg2l(y)
        near = F.relu(self.bn_l(near), inplace=True)
        if not hasattr(conv, "convl2g"):
            return near, None
        whole = conv.convl2g(x)
        if y is not None:
            whole += conv.convg2g(y)
        return near, F.relu(self.bn_g(whole), inplace=True)


class Block(nn.Module):
    def __init__(self):
        super().__init__()
        self.conv1 = Mixed((NEAR, NEAR), (WHOLE, WHOLE))
        self.conv2 = Mixed((NEAR, NEAR), (WHOLE, WHOLE))

    def forward(self, both):
        near, whole = self.conv2(self.conv1(both))
        return near + both[0], whole + both[1]


class LaMa(nn.Module):
    def __init__(self):
        super().__init__()
        down = [Mixed((4, 64), (0, 0), 7), Mixed((64, 128), (0, 0), 3, 2), Mixed((128, 256), (0, 0), 3, 2)]
        down += [Mixed((256, NEAR), (0, WHOLE), 3, 2), *(Block() for _ in range(18))]
        # The makers count every step, those without weights too.
        self.model = nn.ModuleDict({str(i): layer for i, layer in enumerate(down, 1)})
        for i, wide in ((24, 512), (27, 256), (30, 128)):
            self.model[str(i)] = nn.ConvTranspose2d(wide, wide // 2, 3, 2, 1, output_padding=1)
            self.model[str(i + 1)] = nn.BatchNorm2d(wide // 2)
        self.model["34"] = nn.Conv2d(64, 3, 7)

    def forward(self, picture, mask):
        """`picture` (b 3 h w, 0 to 1) and `mask` (b 1 h w, 1 where it goes); h and w divide by 8."""
        both = torch.cat((picture * (1 - mask), mask), 1), None
        for i in range(1, 23):
            both = self.model[str(i)](both)
        x = torch.cat(both, 1)
        del both
        for i in (24, 27, 30):
            # One at a time: here the picture is at its largest, and what is not needed any more goes first.
            x = self.model[str(i)](x)
            x = F.relu(self.model[str(i + 1)](x), inplace=True)
        return self.model["34"](F.pad(x, (3, 3, 3, 3), mode="reflect")).sigmoid()


def network(folder: str | Path) -> nn.Module:
    """The network with its weights, on the processor."""
    with torch.device("meta"):
        net = LaMa()
    found = {k.removeprefix(BEFORE): v for k, v in torchscript_weights(Path(folder) / WEIGHTS).items()}
    net.load_state_dict(found, strict=True, assign=True)
    for m in net.modules():
        if isinstance(m, nn.BatchNorm2d):
            m.num_batches_tracked = None
    return net.requires_grad_(False).train(False)
