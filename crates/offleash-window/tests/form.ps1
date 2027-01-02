# A program with a window, for `windows_of_programs.rs`. It tells what happens to it.
param([switch]$Framed)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$keys = Add-Type -PassThru -Name Keys -Namespace Asked -MemberDefinition '[DllImport("user32.dll")] public static extern short GetKeyState(int key);'
function Tell($text) { [Console]::Out.WriteLine($text); [Console]::Out.Flush() }
$form = New-Object Windows.Forms.Form -Property @{
    FormBorderStyle = 'None'; ClientSize = '300,200'; StartPosition = 'Manual'; Location = '40,40'; BackColor = 'Red'
}
$field = New-Object Windows.Forms.TextBox -Property @{ Location = '10,10'; Width = 200 }
$field.Add_TextChanged({ Tell "typed $($field.Text)" })
# A program can be slow, and the next keys then have to wait.
$field.Add_KeyDown({
    if ($keys::GetKeyState(0xA0) -lt 0) { Tell 'left shift' }
    $busy = [Diagnostics.Stopwatch]::StartNew(); while ($busy.ElapsedMilliseconds -lt 50) { }
})
$place = New-Object Windows.Forms.Panel -Property @{ Location = '10,50'; Size = '280,140'; BackColor = 'Blue' }
$place.Add_MouseDown({ Tell "down $($_.Button) $($_.X),$($_.Y)" })
$place.Add_MouseMove({ if ($_.Button -ne 'None') { Tell "dragged $($_.X),$($_.Y)" } })
$place.Add_MouseUp({ $place.BackColor = 'Lime'; Tell 'up' })
$place.Add_MouseWheel({ Tell "turned $($_.Delta)" })
$form.Controls.AddRange(@($field, $place))
if ($Framed) {
    $form.FormBorderStyle = 'Sizable'; $form.Text = 'Framed'
    $form.Add_FormClosed({ Tell 'closed' })
    $item = New-Object Windows.Forms.MenuItem 'Hello'
    $item.Add_Click({ Tell 'chosen' })
    $top = New-Object Windows.Forms.MenuItem 'File'
    [void]$top.MenuItems.Add($item)
    $form.Menu = New-Object Windows.Forms.MainMenu
    [void]$form.Menu.MenuItems.Add($top)
    # Windows puts it somewhere else each time.
    $second = New-Object Windows.Forms.Form -Property @{
        ClientSize = '150,60'; StartPosition = 'Manual'; Location = '900,700'; Text = 'Second'; Owner = $form
    }
    $second.Add_FormClosing({ $_.Cancel = $true; $second.Hide() })
    $second.Add_Move({ if ($second.Visible) { Tell "second at $($second.Left - $form.Left)" } })
    $place.Add_MouseUp({ if ($_.Button -eq 'Right') { $second.Show() } })
}
[void]$form.ShowDialog()
