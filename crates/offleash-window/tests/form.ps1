# A program with a window, for `windows_of_programs.rs`. It tells what happens to it.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Tell($text) { [Console]::Out.WriteLine($text); [Console]::Out.Flush() }
$form = New-Object Windows.Forms.Form -Property @{
    FormBorderStyle = 'None'; ClientSize = '300,200'; StartPosition = 'Manual'; Location = '40,40'; BackColor = 'Red'
}
$field = New-Object Windows.Forms.TextBox -Property @{ Location = '10,10'; Width = 200 }
$field.Add_TextChanged({ Tell "typed $($field.Text)" })
# A program can be slow, and the next keys then have to wait.
$field.Add_KeyDown({ $busy = [Diagnostics.Stopwatch]::StartNew(); while ($busy.ElapsedMilliseconds -lt 50) { } })
$place = New-Object Windows.Forms.Panel -Property @{ Location = '10,50'; Size = '280,140'; BackColor = 'Blue' }
$place.Add_MouseDown({ Tell "down $($_.Button) $($_.X),$($_.Y)" })
$place.Add_MouseMove({ if ($_.Button -ne 'None') { Tell "dragged $($_.X),$($_.Y)" } })
$place.Add_MouseUp({ $place.BackColor = 'Lime'; Tell 'up' })
$place.Add_MouseWheel({ Tell "turned $($_.Delta)" })
$form.Controls.AddRange(@($field, $place))
[void]$form.ShowDialog()
