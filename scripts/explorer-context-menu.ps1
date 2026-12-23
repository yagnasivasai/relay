[CmdletBinding(DefaultParameterSetName = 'Install')]
param(
    [Parameter(ParameterSetName = 'Install')]
    [string]$Executable = (Join-Path $PSScriptRoot '../target/release/relay.exe'),

    [Parameter(Mandatory, ParameterSetName = 'Remove')]
    [switch]$Remove
)

$ErrorActionPreference = 'Stop'
$verbs = @{
    'Software\Classes\Directory\shell\Relay' = '%1'
    'Software\Classes\Directory\Background\shell\Relay' = '%V'
}
$registry = [Microsoft.Win32.Registry]::CurrentUser

if ($Remove) {
    foreach ($key in $verbs.Keys) {
        $registry.DeleteSubKeyTree($key, $false)
    }
    return
}

$file = Get-Item -LiteralPath $Executable
if ($file -isnot [IO.FileInfo] -or $file.Extension -ne '.exe') {
    throw 'Specify the path to the Relay executable.'
}
$exe = $file.FullName
foreach ($entry in $verbs.GetEnumerator()) {
    $verb = $registry.CreateSubKey($entry.Key)
    try {
        $verb.SetValue('', 'Open with Relay')
        $verb.SetValue('Icon', ('"{0}",0' -f $exe))
        $command = $verb.CreateSubKey('command')
        try {
            # The dot keeps a drive root's trailing backslash away from the closing quote.
            $command.SetValue('', ('"{0}" --directory "{1}\."' -f $exe, $entry.Value))
        } finally {
            $command.Dispose()
        }
    } finally {
        $verb.Dispose()
    }
}
