"""Offline checks for the per-user MSI contract and generated license."""
import importlib.util
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
NS = {"w": "http://wixtoolset.org/schemas/v4/wxs"}
SPEC = importlib.util.spec_from_file_location("windows_license", ROOT / "scripts/windows-license-rtf.py")
license_module = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(license_module)
KEY = r"Software\Dutchman CAD\Dutchman Convert"
# Released component identities and registry key paths must survive UI changes.
COMPONENTS = {
    "Gui": ("64288D1A-B56B-5A99-B814-6E4C534B0809", "InstallDir", "string", "[INSTALLFOLDER]"),
    "Sync": ("B39C5AD6-5379-518E-BD2A-7F1FD74A15F0", "Sync", "integer", "1"),
    "Cli": ("FC9F79B9-9E85-5329-A6B7-9F3F9D7ADEDB", "Cli", "integer", "1"),
    "Mcp": ("AC4A6F62-8565-5E76-BC9A-04CF5F080EE4", "Mcp", "integer", "1"),
    "Electronics": ("70C85CD7-B029-4BCA-98A5-1C9EAE632AD5", "Electronics", "integer", "1"),
    "Notices": ("910B0283-2CF3-5219-A99A-AB5A80F74ED7", "Notices", "integer", "1"),
    "UserPath": ("AFDB8835-23DC-58B6-B1BA-9A6AFF1068C9", "Path", "integer", "1"),
    "StartMenu": ("57F88D13-B1A9-5ECF-9F88-AD43924605B6", "Shortcut", "integer", "1"),
    "StartMenuSync": ("5E73BBEF-9C02-549D-869C-67A17FD61A4F", "SyncShortcut", "integer", "1"),
}


class LicenseTests(unittest.TestCase):
    def test_rtf_escapes_syntax_and_unicode(self):
        result = license_module.license_rtf("a\\b{c}\r\né\t船😀")
        self.assertIn(r"a\\b\{c\}\par" + "\n", result)
        self.assertIn(r"\u233?\tab \u-32199?\u-10179?\u-8704?", result)
        self.assertTrue(result.isascii())
        self.assertTrue(result.startswith(r"{\rtf1"))
        self.assertTrue(result.endswith("}\n"))

    def test_build_time_rtf_contains_the_whole_repository_license(self):
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder) / "license.rtf"
            subprocess.run([sys.executable, str(ROOT / "scripts/windows-license-rtf.py"),
                            str(ROOT / "LICENSE"), str(output)], check=True, timeout=10)
            rtf = output.read_text(encoding="ascii")
        # LICENSE currently uses plain ASCII. Decode the RTF content to catch omissions,
        # extra copies, line ending changes, and accidental RTF syntax in its text.
        body = rtf.split(r"\fs18 ", 1)[1].removesuffix("}\n")
        body = body.replace("\\par\n", "\n")
        body = re.sub(r"\\([\\{}])", r"\1", body)
        self.assertEqual(body, (ROOT / "LICENSE").read_text(encoding="utf-8"))
        self.assertEqual(rtf, license_module.license_rtf(body))


class InstallerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.package = ET.parse(ROOT / "assets/windows/dutchman.wxs").getroot()
        cls.wizard = ET.parse(ROOT / "assets/windows/wizard.wxs").getroot()

    def test_product_location_and_existing_component_identities_stay_stable(self):
        package = self.package.find("w:Package", NS)
        self.assertEqual(package.get("UpgradeCode"), "46DB5FE6-D099-4A7D-AD78-9D644D1D01B6")
        self.assertEqual(package.get("Scope"), "perUser")
        self.assertEqual(package.get("Name"), "Dutchman Convert")
        location = package.find("w:StandardDirectory[@Id='LocalAppDataFolder']/w:Directory[@Name='Programs']/w:Directory[@Id='INSTALLFOLDER']", NS)
        self.assertEqual(location.get("Name"), "Dutchman")
        for name, (guid, value_name, kind, value) in COMPONENTS.items():
            with self.subTest(component=name):
                component = package.find(f".//w:Component[@Id='{name}']", NS)
                self.assertEqual(component.get("Guid"), guid)
                registry = component.find(".//w:RegistryValue[@KeyPath='yes']", NS)
                parent = component.find("w:RegistryKey", NS)
                self.assertEqual(registry.get("Root", parent.get("Root") if parent is not None else None), "HKCU")
                self.assertEqual(registry.get("Key", parent.get("Key") if parent is not None else None), KEY)
                self.assertEqual((registry.get("Name"), registry.get("Type"), registry.get("Value")),
                                 (value_name, kind, value))
        path = package.find(".//w:Environment", NS)
        self.assertEqual(path.attrib, dict(Id="DutchmanPath", Name="PATH", Value="[INSTALLFOLDER]",
                                         Action="set", Part="last", System="no", Permanent="no"))
        sync_id = package.find(".//w:ShortcutProperty", NS)
        self.assertEqual(sync_id.attrib, {"Key": "System.AppUserModel.ID", "Value": "DutchmanCAD.DutchmanSync"})
        display = package.find(".//w:RegistryValue[@Name='DisplayName']", NS)
        self.assertEqual(display.attrib, {"Root": "HKCU", "Key": r"Software\Classes\AppUserModelId\DutchmanCAD.DutchmanSync",
                                         "Name": "DisplayName", "Type": "string", "Value": "Dutchman Sync"})

    def test_desktop_shortcut_is_optional_remembered_and_owned(self):
        desktop = self.package.find(".//w:StandardDirectory[@Id='DesktopFolder']/w:Component", NS)
        self.assertEqual(desktop.get("Guid"), "1843E81C-EB71-4D08-A66F-5E0544BB029D")
        self.assertEqual(desktop.get("Condition"), 'ADDDESKTOPSHORTCUT = "1"')
        self.assertEqual(desktop.get("Transitive"), "yes")
        self.assertIsNone(desktop.get("Permanent"))
        self.assertEqual(desktop.find("w:Shortcut", NS).get("Target"), "[#GuiExe]")
        registry = desktop.find("w:RegistryValue", NS)
        self.assertEqual(registry.attrib, {"Root": "HKCU", "Key": KEY, "Name": "DesktopShortcut",
                                          "Type": "integer", "Value": "1", "KeyPath": "yes"})
        prop = self.package.find(".//w:Property[@Id='ADDDESKTOPSHORTCUT']", NS)
        self.assertIsNone(prop.get("Value"))
        self.assertEqual(prop.get("Secure"), "yes")
        search = self.package.find(".//w:RegistrySearch[@Id='FindDesktopShortcut']", NS)
        self.assertEqual((search.get("Root"), search.get("Key"), search.get("Name")), ("HKCU", KEY, "DesktopShortcut"))
        restore = self.package.find(".//w:SetProperty[@Id='ADDDESKTOPSHORTCUT']", NS)
        self.assertIn('SavedDesktopShortcut = "#1"', restore.get("Condition"))
        self.assertIn("NOT DESKTOPCHOICEMADE", restore.get("Condition"))
        self.assertEqual(restore.get("Sequence"), "both")
        self.assertIsNotNone(self.package.find(".//w:ComponentRef[@Id='DesktopShortcut']", NS))

    def test_launch_is_only_on_finish_and_never_in_the_updater_or_maintenance(self):
        action = self.package.find(".//w:CustomAction[@Id='OpenDutchman']", NS)
        self.assertEqual(action.attrib, dict(Id="OpenDutchman", FileRef="GuiExe", ExeCommand="",
                                            Execute="immediate", Return="asyncNoWait", Impersonate="yes"))
        refs = [node for tree in (self.package, self.wizard) for node in tree.iter()
                if "OpenDutchman" in node.attrib.values() and node is not action]
        self.assertEqual(len(refs), 1)
        event = refs[0]
        self.assertEqual(event.tag, f"{{{NS['w']}}}Publish")
        self.assertEqual((event.get("Dialog"), event.get("Control"), event.get("Event")),
                         ("ExitDialog", "Finish", "DoAction"))
        for guard in ('WixUI_EXITDIALOGOPTIONALCHECKBOX = "1"', "UILevel = 5", "NOT Installed",
                      "NOT REINSTALL", "NOT REMOVE"):
            self.assertIn(guard, event.get("Condition"))
        checked = self.wizard.find(".//w:Property[@Id='WixUI_EXITDIALOGOPTIONALCHECKBOX']", NS)
        self.assertEqual(checked.get("Value"), "1")
        caption = self.wizard.find(".//w:SetProperty[@Id='WixUI_EXITDIALOGOPTIONALCHECKBOXTEXT']", NS)
        self.assertEqual(caption.get("Value"), "Open Dutchman now")
        self.assertIn("NOT Installed", caption.get("Condition"))
        # The updater must never reach the finish page, where the app could be opened.
        updater = (ROOT / "crates/dutchman-gui/src/update/package/msi-update.ps1").read_text()
        self.assertIn("/qb ", updater)

    def test_dialogs_and_navigation_cover_install_and_maintenance(self):
        dialogs = {node.get("Id") for node in self.wizard.findall(".//w:DialogRef", NS)}
        self.assertTrue({"WelcomeDlg", "LicenseAgreementDlg", "ProgressDlg", "ExitDialog", "CancelDlg",
                         "MaintenanceWelcomeDlg", "MaintenanceTypeDlg", "VerifyReadyDlg", "ResumeDlg",
                         "PrepareDlg", "ErrorDlg", "FatalError", "UserExit", "FilesInUse", "MsiRMFilesInUse"} <= dialogs)
        self.assertFalse({"InstallDirDlg", "CustomizeDlg", "SetupTypeDlg"} & dialogs)
        edges = {(e.get("Dialog"), e.get("Control"), e.get("Value"))
                 for e in self.wizard.findall(".//w:Publish[@Event='NewDialog']", NS)}
        for edge in (("WelcomeDlg", "Next", "LicenseAgreementDlg"), ("LicenseAgreementDlg", "Back", "WelcomeDlg"),
                     ("LicenseAgreementDlg", "Next", "DutchmanOptionsDlg"), ("DutchmanOptionsDlg", "Back", "LicenseAgreementDlg"),
                     ("MaintenanceWelcomeDlg", "Next", "MaintenanceTypeDlg"), ("MaintenanceTypeDlg", "Back", "MaintenanceWelcomeDlg"),
                     ("MaintenanceTypeDlg", "RepairButton", "VerifyReadyDlg"), ("MaintenanceTypeDlg", "RemoveButton", "VerifyReadyDlg"),
                     ("VerifyReadyDlg", "Back", "MaintenanceTypeDlg")):
            self.assertIn(edge, edges)
        controls = self.wizard.findall(".//w:Dialog[@Id='DutchmanOptionsDlg']/w:Control[@Type='CheckBox']", NS)
        self.assertEqual(len(controls), 1)
        self.assertEqual(controls[0].get("Property"), "ADDDESKTOPSHORTCUT")
        bitmap = self.wizard.find(".//w:Dialog[@Id='DutchmanOptionsDlg']/w:Control[@Type='Bitmap']", NS)
        self.assertEqual(bitmap.get("Text"), "WixUI_Bmp_Banner")
        self.assertEqual(controls[0].get("Text").replace("&", ""), "Add a shortcut to the desktop")
        self.assertIsNotNone(self.wizard.find(".//w:UIRef[@Id='WixUI_Common']", NS))

    def test_artwork_is_uncompressed_24_bit_at_stock_dimensions(self):
        for name, height in (("banner", 58), ("dialog", 312)):
            with self.subTest(image=name):
                data = (ROOT / f"assets/windows/{name}.bmp").read_bytes()
                self.assertEqual(data[:2], b"BM")
                self.assertEqual(struct.unpack_from("<ii", data, 18), (493, height))
                self.assertEqual(struct.unpack_from("<H", data, 28)[0], 24)
                self.assertEqual(struct.unpack_from("<I", data, 30)[0], 0)
                svg = ET.parse(ROOT / f"assets/windows/{name}.svg")
                self.assertEqual(svg.findall(".//{http://www.w3.org/2000/svg}text"), [])

    def test_every_msi_workflow_pins_the_ui_extension_beside_wix(self):
        builders = []
        for workflow in (ROOT / ".github/workflows").glob("*.yml"):
            source = workflow.read_text()
            if "scripts/windows-msi.ps1" in source:
                builders.append(workflow.name)
                self.assertIn("dotnet tool install --global wix --version 4.0.6", source)
                self.assertIn('wix.exe" extension add --global WixToolset.UI.wixext/4.0.6', source)
                self.assertIn("path: dist/installer-pages/*.png", source)
                self.assertRegex(source, r"(?s)Keep Windows installer pages\s+if: always\(\)")
        self.assertTrue(builders)
        build = (ROOT / "scripts/windows-msi.ps1").read_text()
        self.assertIn("-ext WixToolset.UI.wixext/4.0.6", build)
        self.assertIn("scripts/windows-license-rtf.py LICENSE $licenseRtf", build)
        self.assertIn('"LicenseRtf=$licenseRtf"', build)


if __name__ == "__main__":
    unittest.main()
