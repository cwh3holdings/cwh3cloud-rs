# Each Site gets its own IAM user and access key

Lightsail can't attach IAM roles, so Sites reach S3 and SES with access keys stored in their environment. Rather than one shared key, each Site gets its own IAM user that can only touch its own bucket and send email from its own Domains, capped by a permissions boundary. A leaked environment file from one Site then can't read another Site's files or send email as another Site.
