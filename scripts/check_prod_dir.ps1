$dir = "C:\Users\ritud\AppData\Local\TORI Download Manager"
Get-ChildItem -Path $dir | Select-Object Name, Length
