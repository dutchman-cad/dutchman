"""Generate an authored assembly, using cadmpeg's public synthetic envelope layout.

Recipe: cadmpeg 6118386, codec-sldprt/src/test_support/container.rs
(make_block, outer_header, native_envelope_fixture). No third-party design input.
"""
from pathlib import Path
import struct
import zlib

IDENTITY = "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"
SHIFTED = "0 1 0 0 -1 0 0 0 0 0 1 0 0.03 0 0 1"
MIRRORED = "-1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"


def reference(key, name, transform, suppressed="NO"):
    return (f'<swReference id="{key}" swName="{name}" swReferenceNumber="1" '
            f'swModelRef="8" swSuppressed="{suppressed}" swHidden="NO" '
            f'swIsVirtualComponent="NO" swTransform="{transform}"/>')


def flexible(xml):
    """Give `First` and `Second` the configuration ids of a rigid and a flexible part."""
    for old, new in [
            ('<swModel id="8" ', '<swModel id="8" swConfigurationId="0" '),
            ('<swReference id="4" ', '<swReference id="4" swConfigurationId="0" '),
            ('<swReference id="7" ', '<swReference id="7" swConfigurationId="1" ')]:
        assert xml.count(old) == 1
        xml = xml.replace(old, new)
    return xml


def left_out(xml):
    """Point the suppressed reference at a part of its own, `left_out.sldprt`."""
    for old, new in [
            ('\n </swHeader>', '<swFile id="21" swDocType="PART" '
             r'swPath="W:\authored\LEFT_OUT.SLDPRT"/>' '\n </swHeader>'),
            ('\n  <swModel id="2" ', '<swModel id="20" swName="Left out" '
             'swConfigurationName="Default" swFileRef="21"/>\n  <swModel id="2" '),
            ('swName="Suppressed" swReferenceNumber="1" swModelRef="8"',
             'swName="Suppressed" swReferenceNumber="1" swModelRef="20"')]:
        assert xml.count(old) == 1
        xml = xml.replace(old, new)
    return xml


def generate(part_path=r"W:\authored\SOLIDWORKS_CUBE.SLDPRT", part_type="PART", embedded=False, edit=str):
    type_attr = f' swDocType="{part_type}"' if part_type else ""
    references = "".join([
        reference(4, "First", IDENTITY),
        reference(7, "Second", SHIFTED),
        reference(10, "Suppressed", IDENTITY, "YES"),
        reference(11, "Mirrored", MIRRORED),
    ])
    extra_file = extra_model = children = ""
    if embedded:
        extra_file = r'<swFile id="13" swDocType="PART" swPath="W:\authored\SOLIDWORKS_CUBE.SLDPRT"/>'
        extra_model = '<swModel id="12" swName="Cube" swConfigurationName="Default" swFileRef="13"/>'
        children = reference(14, "Leaf", IDENTITY).replace('swModelRef="8"', 'swModelRef="12"')
    child_model = '<swModel id="8" swName="Cube" swConfigurationName="Default" swFileRef="9"'
    child_model += f'>{children}</swModel>' if embedded else '/>'
    xml = edit(rf'''<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="W:\authored\Assembly.SLDASM"/>
  <swFile id="9"{type_attr} swPath="{part_path}"/>{extra_file}
 </swHeader>
 <swModelList>
  {child_model}{extra_model}
  <swModel id="2" swName="Assembly" swConfigurationName="Default" swFileRef="3">
   {references}
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>''').encode()
    name = b"swXmlContents/COMPINSTANCETREE"
    swapped = bytes(((b << 4) | (b >> 4)) & 255 for b in name)
    compressor = zlib.compressobj(wbits=-15)
    compressed = compressor.compress(xml) + compressor.flush()
    header = bytes.fromhex("140006000800") + struct.pack(
        "<5I", 0x43, zlib.crc32(xml), len(compressed), len(xml), len(swapped))
    output = struct.pack("<I", 1) + struct.pack(">I", 4)
    output += bytes.fromhex("5ad9c887") + header + swapped + compressed
    central = bytes.fromhex("452b7e280000") + header + bytes(4)
    central += struct.pack("<H", 1) + bytes(4) + struct.pack("<I", 0) + swapped
    offset = len(output) - 8
    output += central + bytes.fromhex("9f825e02") + bytes(4)
    output += struct.pack("<HHIIH", 1, 1, len(central), offset, 0)
    return output


PART_KEYWORDS = b'<Keywords Name="Cube"><Configuration Name="Default" SourceIndex="0"/></Keywords>'
PART_MANIFEST = b'''<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swModelList>
  <swModel id="1" swName="Cube" swConfigurationName="Default" swConfigurationId="0"/>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="2" swID="0" swName="Default" swMostRecentConfiguration="YES" swModelRef="1"/>
 </swConfigurationList>
</swSolidWorks>'''


def swap(name):
    return bytes(((b << 4) | (b >> 4)) & 255 for b in name)


def read_sections(data):
    """Return the kind, name, and payload of each section of a native envelope."""
    tail = data.rindex(bytes.fromhex("9f825e02"))
    count, _, size, directory, _ = struct.unpack("<HHIIH", data[tail + 8:])
    assert directory + 8 + size == tail
    found, at = [], 12
    for _ in range(count):
        kind, crc, stored, length, name = struct.unpack("<5I", data[at + 6:at + 26])
        start = at + 26 + name
        payload = zlib.decompress(data[start:start + stored], -15)
        assert (len(payload), zlib.crc32(payload)) == (length, crc)
        found.append((kind, swap(data[at + 26:start]), payload))
        at = start + stored + 4
    return found


def envelope(parts):
    """Write sections as one native envelope."""
    output = struct.pack("<I", 1) + struct.pack(">I", 4)
    central = b""
    for kind, name, payload in parts:
        offset = len(output) - 8
        compressor = zlib.compressobj(wbits=-15)
        compressed = compressor.compress(payload) + compressor.flush()
        header = bytes.fromhex("140006000800") + struct.pack(
            "<5I", kind, zlib.crc32(payload), len(compressed), len(payload), len(name))
        output += bytes.fromhex("5ad9c887") + header + swap(name) + compressed
        central += bytes.fromhex("452b7e280000") + header + bytes(4)
        central += struct.pack("<H", 1) + bytes(4) + struct.pack("<I", offset) + swap(name)
    end = len(output) - 8
    output += central + bytes.fromhex("9f825e02") + bytes(4)
    return output + struct.pack("<HHIIH", len(parts), len(parts), len(central), end, 0)


def named_cube(cube):
    """The cube part with a list of its one configuration, "Default"."""
    # cadmpeg does not read its own `Contents/Keywords-0`, only the member SolidWorks writes.
    parts = [part for part in read_sections(cube) if part[1] != b"Contents/Keywords-0"]
    return envelope([*parts, (0x42, b"swXmlContents/KeyWords", PART_KEYWORDS),
                     (0x43, b"Contents/SolidWorks", PART_MANIFEST)])


if __name__ == "__main__":
    Path(__file__).with_name("placed_cubes.sldasm").write_bytes(generate())

    # An external assembly reference without an embedded component tree.
    Path(__file__).with_name("nested_cubes.sldasm").write_bytes(
        generate(r"W:\authored\placed_cubes.sldasm", None))

    # A local holder with its own embedded component tree and a saved assembly copy.
    Path(__file__).with_name("local_cubes.sldasm").write_bytes(
        generate(r"W:\authored\placed_cubes.sldasm", "ASSEMBLY", embedded=True))

    # The two placed cubes, the second one with a shape of its own in the assembly.
    Path(__file__).with_name("flexible_cubes.sldasm").write_bytes(generate(edit=flexible))

    # The placed cubes, with the suppressed reference naming another part file.
    Path(__file__).with_name("suppressed_part.sldasm").write_bytes(generate(edit=left_out))

    # The cube part, with a list of its one configuration, "Default".
    cube = Path(__file__).with_name("solidworks_cube.sldprt").read_bytes()
    Path(__file__).with_name("solidworks_cube_default.sldprt").write_bytes(named_cube(cube))
