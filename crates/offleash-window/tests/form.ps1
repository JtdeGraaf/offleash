# A program with a window, for `windows_of_programs.rs`.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$form = New-Object Windows.Forms.Form -Property @{
    FormBorderStyle = 'None'; ClientSize = '300,200'; StartPosition = 'Manual'; Location = '40,40'; BackColor = 'Red'
}
[void]$form.ShowDialog()
